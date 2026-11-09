//! `/api/live`: pushes season progress to every page and training-log lines to pages that
//! subscribed to a run (`{"subscribe": "run:<name>"}`, `{"unsubscribe": ...}`).

use std::collections::HashSet;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

use crate::api::{App, Shared};

pub async fn upgrade(ws: WebSocketUpgrade, State(app): State<Shared>) -> Response {
    ws.on_upgrade(move |socket| session(socket, app))
}

fn watch(app: &App, topic: &str, delta: isize) {
    let mut w = app.watched.lock().unwrap();
    let n = w.entry(topic.to_string()).or_insert(0);
    *n = (*n as isize + delta).max(0) as usize;
}

async fn session(mut socket: WebSocket, app: Shared) {
    let mut rx = app.live.subscribe();
    let mut topics: HashSet<String> = HashSet::new();
    loop {
        tokio::select! {
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                if let Message::Text(t) = msg {
                    let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                    if let Some(s) = v["subscribe"].as_str() {
                        if topics.insert(s.to_string()) {
                            watch(&app, s, 1);
                        }
                    }
                    if let Some(s) = v["unsubscribe"].as_str() {
                        if topics.remove(s) {
                            watch(&app, s, -1);
                        }
                    }
                }
            }
            m = rx.recv() => {
                match m {
                    Ok(m) => {
                        if m.topic.as_ref().is_none_or(|t| topics.contains(t))
                            && socket.send(Message::Text(m.text.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
        }
    }
    for t in topics {
        watch(&app, &t, -1);
    }
}
