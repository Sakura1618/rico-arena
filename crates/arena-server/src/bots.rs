//! Bots the server knows: found in the repository (the built-in bot, the SDK baseline
//! bots once built, trained policies in `models/` and in training runs) and uploaded ones
//! (stored under `data/bots/<id>/`, listed in SQLite).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use arena_league::season::BotEntry;
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, State};
use axum::response::Response;
use axum::Json;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::api::{bad, bytes_response, not_found, now_string, ApiResult, App, Shared};
use crate::{runs, store};

#[derive(Clone, Debug, Serialize)]
pub struct BotInfo {
    pub id: String,
    pub runtime: String,
    pub version: String,
    /// builtin | sdk | model | run | upload
    pub source: String,
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub added: String,
    pub note: String,
    /// Whether this machine can run the bot (JavaScript needs Node.js, Python needs
    /// Python 3; decision 0009).
    pub available: bool,
    /// Why not, when `available` is false.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl BotInfo {
    pub fn entry(&self) -> BotEntry {
        BotEntry {
            id: self.id.clone(),
            runtime: self.runtime.clone(),
            path: self.path.clone(),
            version: self.version.clone(),
        }
    }
}

/// SHA-256 of a file, cached by modification time and size.
fn file_sha(app: &App, p: &Path) -> (String, u64) {
    let Ok(m) = std::fs::metadata(p) else {
        return (String::new(), 0);
    };
    let (mt, size) = (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len());
    let mut cache = app.hashes.lock().unwrap();
    if let Some((t, s, h)) = cache.get(p) {
        if *t == mt && *s == size {
            return (h.clone(), size);
        }
    }
    let h = std::fs::read(p)
        .map(|b| {
            Sha256::digest(&b)
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect::<String>()
        })
        .unwrap_or_default();
    cache.insert(p.to_path_buf(), (mt, size, h.clone()));
    (h, size)
}

fn found(app: &App, id: &str, runtime: &str, source: &str, path: &Path, note: &str) -> BotInfo {
    let (sha256, size) = file_sha(app, path);
    BotInfo {
        id: id.into(),
        runtime: runtime.into(),
        version: if sha256.is_empty() {
            "1".into()
        } else {
            sha256[..8].into()
        },
        source: source.into(),
        path: path.display().to_string(),
        sha256,
        size,
        added: String::new(),
        note: note.into(),
        available: true,
        reason: String::new(),
    }
}

/// Every bot, the found ones first.
pub fn all(app: &App) -> Vec<BotInfo> {
    let root = &app.cfg.root;
    let mut out = vec![BotInfo {
        id: "builtin".into(),
        runtime: "builtin".into(),
        version: "1".into(),
        source: "builtin".into(),
        path: String::new(),
        sha256: String::new(),
        size: 0,
        added: String::new(),
        note: "内置脚本 bot（arena-ai BasicBot）".into(),
        available: true,
        reason: String::new(),
    }];
    // (id, runtime, places: in an installed package, then in the repository, note)
    let sdk = [
        (
            "rust-basic",
            "wasm",
            &[
                "bots/rust-basic.wasm",
                "sdk/rust/target/wasm32-unknown-unknown/release/basic_bot.wasm",
            ][..],
            "Rust 基线 bot",
        ),
        (
            "cpp-basic",
            "wasm",
            &["bots/cpp-basic.wasm", "sdk/cpp/build/basic.wasm"][..],
            "C++ 基线 bot",
        ),
        (
            "ts-basic",
            "js",
            &["sdk/ts/bots/basic.ts"][..],
            "TypeScript 基线 bot",
        ),
        (
            "py-basic",
            "python",
            &["sdk/python/bots/basic.py"][..],
            "Python 基线 bot",
        ),
    ];
    for (id, rt, places, note) in sdk {
        if let Some(p) = places.iter().map(|rel| root.join(rel)).find(|p| p.exists()) {
            out.push(found(app, id, rt, "sdk", &p, note));
        }
    }
    if let Ok(rd) = std::fs::read_dir(root.join("models")) {
        let mut models: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "policy"))
            .collect();
        models.sort();
        for p in models {
            let id = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            out.push(found(app, &id, "policy", "model", &p, "已存档的训练策略"));
        }
    }
    for run in runs::discover(app) {
        for cp in &run.checkpoints {
            let p = run.dir.join(cp);
            let stem = Path::new(cp)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            out.push(found(
                app,
                &format!("{}:{stem}", run.name),
                "policy",
                "run",
                &p,
                "训练中的检查点",
            ));
        }
    }
    if let Ok(rows) = store::bots(&app.db.lock().unwrap()) {
        out.extend(rows.into_iter().map(|r| BotInfo {
            id: r.id,
            runtime: r.runtime,
            version: r.version,
            source: "upload".into(),
            path: r.path,
            sha256: r.sha256,
            size: r.size,
            added: r.added,
            note: r.note,
            available: true,
            reason: String::new(),
        }));
    }
    for b in &mut out {
        if let Err(reason) = app.cfg.runtimes.check(&b.runtime) {
            b.available = false;
            b.reason = reason;
        }
    }
    out
}

pub fn resolve(app: &App, id: &str) -> Option<BotInfo> {
    all(app).into_iter().find(|b| b.id == id)
}

pub async fn list(State(app): State<Shared>) -> Json<Vec<BotInfo>> {
    Json(
        tokio::task::spawn_blocking(move || all(&app))
            .await
            .unwrap_or_default(),
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        && !id.starts_with(['.', '-'])
}

/// `POST /api/bots?id=&runtime=&filename=` with the file as the body.
pub async fn upload(
    State(app): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult<Json<BotInfo>> {
    let id = q.get("id").cloned().unwrap_or_default();
    if !valid_id(&id) {
        return Err(bad("编号只能用小写字母、数字和 - _ .，最多 40 个字符"));
    }
    let runtime = q.get("runtime").cloned().unwrap_or_default();
    let filename = q.get("filename").cloned().unwrap_or_default();
    let ext = Path::new(&filename)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let want = match runtime.as_str() {
        "wasm" => &["wasm"][..],
        "js" => &["js", "mjs", "ts"][..],
        "python" => &["py"][..],
        "policy" => &["policy"][..],
        _ => return Err(bad("runtime 必须是 wasm、js、python 或 policy")),
    };
    if !want.contains(&ext.as_str()) {
        return Err(bad(format!(
            "{runtime} bot 的文件扩展名应为 {}",
            want.join("、")
        )));
    }
    if body.is_empty() {
        return Err(bad("空文件"));
    }
    let app2 = app.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || -> ApiResult<BotInfo> {
        let app = app2;
        if all(&app)
            .iter()
            .any(|b| b.id == id2 && b.source != "upload")
        {
            return Err(bad(format!("{id2} 已被仓库里的 bot 占用")));
        }
        // check the file loads before keeping it
        match runtime.as_str() {
            "wasm" => {
                let rt = arena_botrt::wasm::WasmRuntime::new()?;
                rt.load(&body)
                    .map_err(|e| bad(format!("WASM 模块无法加载：{e}")))?;
            }
            "policy" => {
                arena_policy::Policy::decode(&body)
                    .map_err(|e| bad(format!("策略文件无效：{e}")))?;
            }
            "js" | "python" => {
                std::str::from_utf8(&body).map_err(|_| bad("源文件不是 UTF-8 文本"))?;
            }
            _ => {}
        }
        let dir = app.cfg.data.join("bots").join(&id2);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!("bot.{ext}");
        let path = dir.join(&name);
        std::fs::write(&path, &body).map_err(|e| e.to_string())?;
        let sha: String = Sha256::digest(&body)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        let row = store::BotRow {
            id: id2.clone(),
            runtime: runtime.clone(),
            version: sha[..8].to_string(),
            path: path.display().to_string(),
            sha256: sha,
            size: body.len() as u64,
            added: now_string(),
            note: filename.clone(),
        };
        store::put_bot(&app.db.lock().unwrap(), &row)?;
        app.push(None, json!({ "type": "bots" }));
        Ok(resolve(&app, &id2).expect("just stored"))
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Json)
}

pub async fn remove(
    State(app): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let gone = store::delete_bot(&app.db.lock().unwrap(), &id)?;
    if !gone {
        return Err(not_found("只能删除上传的 bot"));
    }
    let _ = std::fs::remove_dir_all(app.cfg.data.join("bots").join(&id));
    app.push(None, json!({ "type": "bots" }));
    Ok(Json(json!({ "ok": true })))
}

/// The bot's file: the web app loads trained policies from here to run them in the page.
pub async fn file(State(app): State<Shared>, UrlPath(id): UrlPath<String>) -> ApiResult<Response> {
    let b = tokio::task::spawn_blocking({
        let app = app.clone();
        move || resolve(&app, &id)
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| not_found("no such bot"))?;
    if b.path.is_empty() {
        return Err(not_found("the built-in bot has no file"));
    }
    let bytes = std::fs::read(&b.path).map_err(|e| e.to_string())?;
    Ok(bytes_response(bytes))
}
