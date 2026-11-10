//! Shared state, the router, and the small endpoints (info, saved replays).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tokio::sync::broadcast;
use tower_http::services::{ServeDir, ServeFile};

use crate::{bots, botws, live, runs, seasons, store, Config};

/// A message for `/api/live`: `topic` None goes to everyone, `run:<name>` to subscribers.
#[derive(Clone, Debug)]
pub struct LiveMsg {
    pub topic: Option<String>,
    pub text: String,
}

pub struct App {
    pub cfg: Config,
    pub db: Mutex<Connection>,
    pub live: broadcast::Sender<LiveMsg>,
    pub queue: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    /// Live subscriptions per topic (the run watcher reads only watched runs).
    pub watched: Mutex<HashMap<String, usize>>,
    pub hashes: Mutex<HashMap<PathBuf, (SystemTime, u64, String)>>,
    /// Lines of each training log by path: (bytes counted, lines in them).
    pub line_counts: Mutex<HashMap<PathBuf, (u64, usize)>>,
}

impl App {
    pub fn open(cfg: Config) -> Result<App, String> {
        let db = store::open(&cfg.data.join("arena.sqlite"))?;
        let (live, _) = broadcast::channel(1024);
        Ok(App {
            cfg,
            db: Mutex::new(db),
            live,
            queue: Mutex::new(None),
            watched: Mutex::new(HashMap::new()),
            hashes: Mutex::new(HashMap::new()),
            line_counts: Mutex::new(HashMap::new()),
        })
    }

    pub fn push(&self, topic: Option<String>, value: serde_json::Value) {
        let _ = self.live.send(LiveMsg {
            topic,
            text: value.to_string(),
        });
    }
}

pub type Shared = Arc<App>;

/// An error answered as `{"error": ...}` with a status.
pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<String> for ApiError {
    fn from(e: String) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e)
    }
}

pub fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

pub fn not_found(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, msg.into())
}

pub type ApiResult<T> = Result<T, ApiError>;

pub fn bytes_response(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response()
}

pub fn now_string() -> String {
    // RFC 3339 in UTC without a date library: days since the epoch to a civil date
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

pub fn mtime_ms(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// A name safe as a file name: letters, digits, `-`, `_`, `.`; at most 80 characters.
pub fn safe_name(s: &str) -> Option<String> {
    let ok = !s.is_empty()
        && s.len() <= 80
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    ok.then(|| s.to_string())
}

pub fn router(app: Shared) -> Router {
    let index = app.cfg.app.join("index.html");
    let web = ServeDir::new(&app.cfg.app).fallback(ServeFile::new(index));
    Router::new()
        .route("/api/info", get(info))
        .route("/api/bots", get(bots::list).post(bots::upload))
        .route("/api/bots/{id}", delete(bots::remove))
        .route("/api/bots/{id}/file", get(bots::file))
        .route("/api/seasons", get(seasons::list).post(seasons::create))
        .route("/api/seasons/{id}", get(seasons::detail))
        .route("/api/seasons/{id}/games", get(seasons::games))
        .route("/api/seasons/{id}/replays/{index}", get(seasons::replay))
        .route("/api/replays", get(replays).post(save_replay))
        .route("/api/replays/{name}", get(replay_file))
        .route("/api/runs", get(runs::list))
        .route("/api/runs/{name}/log", get(runs::log))
        .route("/api/runs/{name}/checkpoints", get(runs::checkpoints))
        .route("/api/live", get(live::upgrade))
        .route("/api/bot", get(botws::upgrade))
        .route(
            "/api/{*rest}",
            get(|| async { not_found("no such endpoint") })
                .post(|| async { not_found("no such endpoint") }),
        )
        .fallback_service(web)
        .layer(DefaultBodyLimit::max(64 << 20))
        .layer(axum::middleware::map_response(security_headers))
        .layer(axum::middleware::from_fn_with_state(
            crate::guard::Allowed::for_addr(app.cfg.addr),
            crate::guard::check,
        ))
        .with_state(app)
}

/// What the web app needs and nothing more (M7 security review): its own scripts and the
/// kernel's WebAssembly, inline style attributes (React), fonts and icons inlined as data
/// URLs, requests and WebSockets to this server only. No framing (clickjacking a page that
/// can start seasons and delete bots), no plugins, no form posts elsewhere.
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

#[derive(Serialize)]
struct Info {
    name: &'static str,
    version: &'static str,
    kernel: u32,
    rules: String,
    api: u32,
    #[serde(rename = "dataDir")]
    data_dir: String,
    #[serde(rename = "runsRoots")]
    runs_roots: Vec<String>,
    /// Which bot runtimes this machine has (decision 0009).
    runtimes: crate::runtimes::Runtimes,
    /// The package manifest when running from an installed package, else null.
    package: Option<serde_json::Value>,
}

async fn info(State(app): State<Shared>) -> Json<Info> {
    Json(Info {
        name: "arena-server",
        version: env!("CARGO_PKG_VERSION"),
        kernel: arena_core::KERNEL_VERSION,
        rules: format!("{:016x}", arena_core::RULES_HASH),
        api: arena_proto::API_VERSION,
        data_dir: app.cfg.data.display().to_string(),
        runs_roots: app
            .cfg
            .runs
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        runtimes: app.cfg.runtimes.clone(),
        package: app.cfg.package.clone(),
    })
}

// ---- replays of games played in the browser ---------------------------------------------------

fn replays_dir(app: &App) -> PathBuf {
    app.cfg.data.join("replays")
}

async fn replays(State(app): State<Shared>) -> ApiResult<Json<Vec<serde_json::Value>>> {
    let dir = replays_dir(&app);
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "rep") {
                let size = e.metadata().map_or(0, |m| m.len());
                let name = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                out.push(json!({ "name": name, "size": size, "saved": mtime_ms(&p) }));
            }
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["saved"].as_u64().unwrap_or(0)));
    Ok(Json(out))
}

async fn save_replay(
    State(app): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult<Json<serde_json::Value>> {
    let name = q
        .get("name")
        .and_then(|n| safe_name(n))
        .ok_or_else(|| bad("name: letters, digits, - _ . only"))?;
    arena_replay::Replay::decode(&body).map_err(|e| bad(format!("not a replay: {e}")))?;
    let dir = replays_dir(&app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.rep"));
    std::fs::write(&path, &body).map_err(|e| e.to_string())?;
    Ok(Json(
        json!({ "name": name, "size": body.len(), "saved": mtime_ms(&path) }),
    ))
}

async fn replay_file(
    State(app): State<Shared>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<Response> {
    let name = safe_name(&name).ok_or_else(|| bad("bad name"))?;
    let bytes = std::fs::read(replays_dir(&app).join(format!("{name}.rep")))
        .map_err(|_| not_found("no such replay"))?;
    Ok(bytes_response(bytes))
}
