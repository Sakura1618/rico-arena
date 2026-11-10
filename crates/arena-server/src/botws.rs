//! `/api/bot`: runs one uploaded bot (WebAssembly, JavaScript/TypeScript or Python) for a
//! game played in the browser (decision 0007). The page runs the kernel and sends protocol
//! v1 messages; the bot runs here under the league's runtimes and budgets.
//!
//! ```text
//! page -> {"bot": "<id>", "seat": n}          server -> {"loaded": true} | {"error": ...}
//! page -> [u32 seq][Start]                    server -> {"started": true} | {"sitOut": true} | {"fault": ...}
//! page -> [u32 seq][State]   (each decision)  server -> [u32 seq][Action] | {"skip": seq} | {"fault": ...}
//! ```
//!
//! The bot lives on a thread of its own: its calls block (a Node or Python process, or
//! Wasmtime), and one slow bot must not hold up the server.

use std::path::PathBuf;
use std::sync::mpsc;

use arena_botrt::{Bot, Fault};
use arena_league::season::{spawn_bot, SeasonConfig, ThreadCtx};
use arena_proto::{Action, Start, State as ProtoState};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use serde_json::{json, Value};
use tokio::sync::mpsc as tmpsc;

use crate::api::Shared;
use crate::bots;

pub async fn upgrade(ws: WebSocketUpgrade, State(app): State<Shared>) -> Response {
    ws.on_upgrade(move |socket| session(socket, app))
}

enum Req {
    Start(Box<Start>),
    Decide(u32, Box<ProtoState>),
}

enum Reply {
    Text(Value),
    Action(u32, Action),
}

/// The provisional season's budgets (decision 0005), the same a league season gets.
fn live_config(root: &std::path::Path) -> SeasonConfig {
    serde_json::from_value(json!({
        "name": "live",
        "seed": 0,
        "bots": [],
        "js_worker": root.join("runtime/js/worker.mjs"),
        "python_sdk": root.join("sdk/python"),
    }))
    .expect("defaults")
}

fn fault_text(f: &Fault) -> String {
    f.to_string()
}

fn run_bot(mut bot: Box<dyn Bot>, rx: mpsc::Receiver<Req>, tx: tmpsc::UnboundedSender<Reply>) {
    for req in rx {
        let out = match req {
            Req::Start(start) => match bot.start(&start) {
                Ok(d) if d.action.is_some() => Reply::Text(json!({ "started": true })),
                Ok(_) => Reply::Text(json!({ "sitOut": true })),
                Err(f) => Reply::Text(json!({ "fault": fault_text(&f) })),
            },
            Req::Decide(seq, state) => match bot.decide(None, &state) {
                Ok(d) => match d.action {
                    Some(a) => Reply::Action(seq, a),
                    None => Reply::Text(json!({ "skip": seq })),
                },
                Err(f) => Reply::Text(json!({ "fault": fault_text(&f) })),
            },
        };
        let stop = matches!(&out, Reply::Text(v) if v.get("fault").is_some());
        if tx.send(out).is_err() || stop {
            break;
        }
    }
}

async fn session(mut socket: WebSocket, app: Shared) {
    // the first message names the bot and the seat
    let hello = loop {
        match socket.recv().await {
            Some(Ok(Message::Text(t))) => {
                break serde_json::from_str::<Value>(&t).unwrap_or(Value::Null)
            }
            Some(Ok(_)) => continue,
            _ => return,
        }
    };
    let id = hello["bot"].as_str().unwrap_or_default().to_string();
    let seat = hello["seat"].as_u64().unwrap_or(0) as usize;
    let say = |v: Value| Message::Text(v.to_string().into());
    let info = {
        let app = app.clone();
        let id = id.clone();
        tokio::task::spawn_blocking(move || bots::resolve(&app, &id))
            .await
            .ok()
            .flatten()
    };
    let Some(info) = info else {
        let _ = socket
            .send(say(json!({ "error": format!("没有这个 bot：{id}") })))
            .await;
        return;
    };
    if !matches!(info.runtime.as_str(), "wasm" | "js" | "python") {
        let _ = socket
            .send(say(json!({ "error": "内置 bot 和训练策略在页面里运行" })))
            .await;
        return;
    }
    if !info.available {
        let _ = socket
            .send(say(
                json!({ "error": format!("{id} 不可用：{}", info.reason) }),
            ))
            .await;
        return;
    }
    let root: PathBuf = app.cfg.root.clone();
    let (req_tx, req_rx) = mpsc::channel::<Req>();
    let (rep_tx, mut rep_rx) = tmpsc::unbounded_channel::<Reply>();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name(format!("bot {id}"))
        .spawn(move || {
            let cfg = live_config(&root);
            let mut ctx = ThreadCtx::default();
            match spawn_bot(&info.entry(), &cfg, &root, &mut ctx, seat) {
                Ok(bot) => {
                    let _ = ready_tx.send(Ok(()));
                    run_bot(bot, req_rx, rep_tx);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })
        .expect("bot thread");
    match ready_rx.await {
        Ok(Ok(())) => {
            if socket.send(say(json!({ "loaded": true }))).await.is_err() {
                return;
            }
        }
        Ok(Err(e)) => {
            let _ = socket.send(say(json!({ "error": e }))).await;
            return;
        }
        Err(_) => return,
    }
    let mut started = false;
    loop {
        tokio::select! {
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                let Message::Binary(b) = msg else { continue };
                if b.len() < 4 {
                    continue;
                }
                let seq = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let body = &b[4..];
                let req = if !started {
                    started = true;
                    Start::read(body).map(|s| Req::Start(Box::new(s)))
                } else {
                    ProtoState::read(body).map(|s| Req::Decide(seq, Box::new(s)))
                };
                let Some(req) = req else {
                    let _ = socket.send(say(json!({ "fault": "malformed message" }))).await;
                    break;
                };
                if req_tx.send(req).is_err() {
                    break;
                }
            }
            r = rep_rx.recv() => {
                let Some(r) = r else { break };
                let m = match r {
                    Reply::Text(v) => say(v),
                    Reply::Action(seq, a) => {
                        let mut b = vec![0u8; 4 + Action::SIZE];
                        b[..4].copy_from_slice(&seq.to_le_bytes());
                        a.write(&mut b[4..]);
                        Message::Binary(b.into())
                    }
                };
                if socket.send(m).await.is_err() {
                    break;
                }
            }
        }
    }
    // dropping the request channel ends the bot thread, which drops the bot (and its process)
}
