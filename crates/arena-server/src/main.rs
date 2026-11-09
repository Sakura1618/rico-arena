//! The local server (decision 0007): one program that hosts the web app and its data.
//!
//! ```text
//! arena-server [--port 8770] [--bind 127.0.0.1] [--root .] [--data data]
//!              [--app web/app/dist] [--runs DIR]...
//! ```
//!
//! - `/` the web app (`web/app/dist`, built with `npm run build` in `web/app`)
//! - `/api/info`, `/api/bots`, `/api/seasons`, `/api/replays`, `/api/runs`: JSON over HTTP
//! - `/api/live`: WebSocket pushing season progress and training-log lines
//! - `/api/bot`: WebSocket running one uploaded bot for a game played in the browser
//!
//! `--root` is the repository (the JavaScript worker, the SDK baseline bots and `models/`
//! are found from it). `--runs` adds a directory of training runs (each a subdirectory
//! with `log.jsonl`); by default the WSL home directories' `rico-runs` and `data/runs`.

mod api;
mod bots;
mod botws;
mod guard;
mod live;
mod runs;
mod seasons;
mod store;

use std::net::SocketAddr;

use axum::serve::ListenerExt;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Config {
    pub root: PathBuf,
    pub data: PathBuf,
    pub app: PathBuf,
    pub runs: Vec<PathBuf>,
    pub addr: SocketAddr,
}

fn args() -> Result<Config, String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = Config {
        root: PathBuf::from("."),
        data: PathBuf::from("data"),
        app: PathBuf::from("web/app/dist"),
        runs: Vec::new(),
        addr: "127.0.0.1:8770".parse().unwrap(),
    };
    let (mut port, mut bind) = (8770u16, String::from("127.0.0.1"));
    let mut i = 0;
    while i < a.len() {
        let v = a.get(i + 1).cloned();
        let need = || v.clone().ok_or(format!("{} needs a value", a[i]));
        match a[i].as_str() {
            "--port" => port = need()?.parse().map_err(|_| "bad --port")?,
            "--bind" => bind = need()?,
            "--root" => cfg.root = PathBuf::from(need()?),
            "--data" => cfg.data = PathBuf::from(need()?),
            "--app" => cfg.app = PathBuf::from(need()?),
            "--runs" => cfg.runs.push(PathBuf::from(need()?)),
            "-h" | "--help" => {
                return Err("usage: arena-server [--port 8770] [--bind 127.0.0.1] [--root .] [--data data] [--app web/app/dist] [--runs DIR]...".into())
            }
            other => return Err(format!("unknown argument {other}")),
        }
        i += 2;
    }
    cfg.addr = format!("{bind}:{port}")
        .parse()
        .map_err(|e| format!("{bind}:{port}: {e}"))?;
    // absolute, but not the verbatim form that canonicalize gives on Windows: paths for
    // Node and Python are built from it with forward slashes
    cfg.root = std::path::absolute(&cfg.root).map_err(|e| format!("--root: {e}"))?;
    if !cfg.root.join("Cargo.toml").exists() {
        return Err(format!(
            "--root {} is not the repository",
            cfg.root.display()
        ));
    }
    if cfg.data.is_relative() {
        cfg.data = cfg.root.join(&cfg.data);
    }
    if cfg.app.is_relative() {
        cfg.app = cfg.root.join(&cfg.app);
    }
    if cfg.runs.is_empty() {
        cfg.runs = runs::default_roots(&cfg.data);
    }
    Ok(cfg)
}

fn main() {
    let cfg = match args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("arena-server: {e}");
            std::process::exit(2);
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Err(e) = rt.block_on(serve(cfg)) {
        eprintln!("arena-server: {e}");
        std::process::exit(1);
    }
}

async fn serve(cfg: Config) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.data).map_err(|e| format!("{}: {e}", cfg.data.display()))?;
    let addr = cfg.addr;
    let app = Arc::new(api::App::open(cfg)?);
    seasons::start_worker(app.clone());
    runs::start_watcher(app.clone());
    let router = api::router(app.clone());
    // bot decisions are small request-reply messages: without TCP_NODELAY, Nagle's
    // algorithm and delayed acknowledgements hold each reply for tens of milliseconds
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("{addr}: {e}"))?
        .tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        });
    println!("RicoArena server on http://{addr}/");
    println!("  data {}", app.cfg.data.display());
    for r in &app.cfg.runs {
        println!("  training runs {}", r.display());
    }
    if !app.cfg.app.join("index.html").exists() {
        println!(
            "  the web app is not built yet: cd web/app && npm ci && npm run build ({})",
            app.cfg.app.display()
        );
    }
    axum::serve(listener, router)
        .await
        .map_err(|e| e.to_string())
}
