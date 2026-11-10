//! The local server (decision 0007): one program that hosts the web app and its data.
//!
//! ```text
//! arena-server [--port 8770] [--bind 127.0.0.1] [--root DIR] [--data DIR]
//!              [--app DIR] [--runs DIR]... [--no-browser | --open]
//! ```
//!
//! - `/` the web app (`web/app/dist`, built with `npm run build` in `web/app`)
//! - `/api/info`, `/api/bots`, `/api/seasons`, `/api/replays`, `/api/runs`: JSON over HTTP
//! - `/api/live`: WebSocket pushing season progress and training-log lines
//! - `/api/bot`: WebSocket running one uploaded bot for a game played in the browser
//!
//! `--root` is the repository or an installed package (decision 0009: a folder with
//! `rico-arena.json`, where the program itself lives). The JavaScript worker, the SDK
//! baseline bots and `models/` are found from it. By default it is the program's folder
//! when that is a package, otherwise the current directory. `--runs` adds a directory of
//! training runs (each a subdirectory with `log.jsonl`); by default the WSL home
//! directories' `rico-runs` and `data/runs`. Started from a package, the server opens the
//! web app in the default browser (`--no-browser` to keep it closed).

mod api;
mod bots;
mod botws;
mod guard;
mod live;
mod runs;
mod runtimes;
mod seasons;
mod store;

use std::io::{IsTerminal, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::serve::ListenerExt;

/// The package manifest's file name (decision 0009).
pub const MANIFEST: &str = "rico-arena.json";

pub struct Config {
    pub root: PathBuf,
    pub data: PathBuf,
    pub app: PathBuf,
    pub runs: Vec<PathBuf>,
    pub addr: SocketAddr,
    /// The manifest when running from an installed package.
    pub package: Option<serde_json::Value>,
    pub open_browser: bool,
    pub runtimes: runtimes::Runtimes,
}

const USAGE: &str = "usage: arena-server [--port 8770] [--bind 127.0.0.1] [--root DIR] [--data DIR] [--app DIR] [--runs DIR]... [--no-browser | --open] | --version";

/// The program's folder when it is an installed package.
fn package_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join(MANIFEST).is_file().then(|| dir.to_path_buf())
}

/// Whether files can be created in `dir` (creating it if needed).
fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Where a package keeps its data when its own folder is read-only.
fn user_data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("RicoArena"))
    } else if let Some(d) = std::env::var_os("XDG_DATA_HOME") {
        Some(PathBuf::from(d).join("rico-arena"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/rico-arena"))
    }
}

fn args() -> Result<Config, String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mut port, mut bind) = (8770u16, String::from("127.0.0.1"));
    let (mut root, mut data, mut app) = (None, None, None);
    let mut runs = Vec::new();
    let mut browser: Option<bool> = None;
    let mut i = 0;
    while i < a.len() {
        let flag = a[i].as_str();
        match flag {
            "-h" | "--help" => return Err(USAGE.into()),
            "--version" => {
                // what the packaging script writes into the package manifest
                println!(
                    "{}",
                    serde_json::json!({
                        "name": "arena-server",
                        "version": env!("CARGO_PKG_VERSION"),
                        "kernel": arena_core::KERNEL_VERSION,
                        "rules": format!("{:016x}", arena_core::RULES_HASH),
                        "api": arena_proto::API_VERSION,
                    })
                );
                std::process::exit(0);
            }
            "--no-browser" => {
                browser = Some(false);
                i += 1;
                continue;
            }
            "--open" => {
                browser = Some(true);
                i += 1;
                continue;
            }
            _ => {}
        }
        let v = a
            .get(i + 1)
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value"))?;
        match flag {
            "--port" => port = v.parse().map_err(|_| "bad --port")?,
            "--bind" => bind = v,
            "--root" => root = Some(PathBuf::from(v)),
            "--data" => data = Some(PathBuf::from(v)),
            "--app" => app = Some(PathBuf::from(v)),
            "--runs" => runs.push(PathBuf::from(v)),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
        i += 2;
    }
    let addr: SocketAddr = format!("{bind}:{port}")
        .parse()
        .map_err(|e| format!("{bind}:{port}: {e}"))?;
    let root = root
        .or_else(package_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    // absolute, but not the verbatim form that canonicalize gives on Windows: paths for
    // Node and Python are built from it with forward slashes
    let root = std::path::absolute(&root).map_err(|e| format!("--root: {e}"))?;
    let manifest = root.join(MANIFEST);
    let package = if manifest.is_file() {
        let text = std::fs::read_to_string(&manifest)
            .map_err(|e| format!("{}: {e}", manifest.display()))?;
        Some(
            serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|e| format!("{}: {e}", manifest.display()))?,
        )
    } else if root.join("Cargo.toml").is_file() {
        None
    } else {
        return Err(format!(
            "--root {} is neither the repository nor an installed package",
            root.display()
        ));
    };
    let app = match app {
        Some(p) if p.is_relative() => root.join(p),
        Some(p) => p,
        None if package.is_some() => root.join("app"),
        None => root.join("web/app/dist"),
    };
    let data = match data {
        Some(p) if p.is_relative() => root.join(p),
        Some(p) => p,
        None => {
            let here = root.join("data");
            if package.is_some() && !writable(&here) {
                user_data_dir().unwrap_or(here)
            } else {
                here
            }
        }
    };
    if runs.is_empty() {
        runs = runs::default_roots(&data);
    }
    let open_browser = browser.unwrap_or(package.is_some());
    let runtimes = runtimes::detect(&root);
    Ok(Config {
        root,
        data,
        app,
        runs,
        addr,
        package,
        open_browser,
        runtimes,
    })
}

/// Opens `url` in the default browser; false when no opener could be started.
fn open_in_browser(url: &str) -> bool {
    #[cfg(windows)]
    let started = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let started = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let started = std::process::Command::new("xdg-open")
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    started.is_ok()
}

/// The address to reach the server at from this machine (a wildcard bind is reached on
/// the loopback address).
fn local_addr(addr: SocketAddr) -> SocketAddr {
    let mut a = addr;
    if a.ip().is_unspecified() {
        a.set_ip(if a.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    a
}

/// Whether another RicoArena server answers at `addr` (a plain HTTP/1.1 request, no client
/// library).
fn already_running(addr: SocketAddr) -> bool {
    let a = local_addr(addr);
    let Ok(mut s) = TcpStream::connect_timeout(&a, Duration::from_secs(2)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let req = format!("GET /api/info HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut body = Vec::new();
    let _ = s.take(64 << 10).read_to_end(&mut body);
    String::from_utf8_lossy(&body).contains("\"name\":\"arena-server\"")
}

/// Keeps a console window open on an error, so a double-clicked program's message can be
/// read before the window closes.
fn exit_with(code: i32, message: &str, package: bool) -> ! {
    eprintln!("arena-server: {message}");
    if package && std::io::stdin().is_terminal() {
        eprintln!("按回车键退出。");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(code);
}

fn main() {
    let cfg = match args() {
        Ok(c) => c,
        Err(e) => exit_with(2, &e, package_dir().is_some()),
    };
    let package = cfg.package.is_some();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Err(e) = rt.block_on(serve(cfg)) {
        exit_with(1, &e, package);
    }
}

async fn serve(cfg: Config) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.data).map_err(|e| format!("{}: {e}", cfg.data.display()))?;
    let addr = cfg.addr;
    let url = format!("http://{}/", local_addr(addr));
    // bot decisions are small request-reply messages: without TCP_NODELAY, Nagle's
    // algorithm and delayed acknowledgements hold each reply for tens of milliseconds
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l.tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        }),
        Err(e)
            if e.kind() == std::io::ErrorKind::AddrInUse
                && tokio::task::spawn_blocking(move || already_running(addr))
                    .await
                    .unwrap_or(false) =>
        {
            println!("RicoArena is already running at {url}");
            if cfg.open_browser {
                open_in_browser(&url);
            }
            return Ok(());
        }
        Err(e) => {
            return Err(format!(
                "{addr}: {e} (another program uses the port? try --port 8771)"
            ))
        }
    };
    let app = Arc::new(api::App::open(cfg)?);
    seasons::start_worker(app.clone());
    runs::start_watcher(app.clone());
    let router = api::router(app.clone());
    match &app.cfg.package {
        Some(m) => println!(
            "RicoArena {} 已启动：{url}\n关闭这个窗口（或按 Ctrl+C）即停止服务。",
            m["version"].as_str().unwrap_or("?")
        ),
        None => println!("RicoArena server on {url}"),
    }
    println!("  data {}", app.cfg.data.display());
    for r in &app.cfg.runs {
        println!("  training runs {}", r.display());
    }
    let rts = &app.cfg.runtimes;
    for (name, r) in [("js", &rts.js), ("python", &rts.python)] {
        if r.ok {
            println!("  {name} bots: {}", r.version);
        } else {
            println!("  {name} bots unavailable: {}", r.reason);
        }
    }
    if !app.cfg.app.join("index.html").exists() {
        println!(
            "  the web app is not built yet: cd web/app && npm ci && npm run build ({})",
            app.cfg.app.display()
        );
    }
    if !addr.ip().is_loopback() {
        println!(
            "  listening on {addr}: other machines may watch, but only this machine may upload bots, start seasons or run bots"
        );
    }
    if app.cfg.open_browser && !open_in_browser(&url) {
        println!("  open {url} in a browser");
    }
    // the peer's address is what the guard tells this machine from others by
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .map_err(|e| e.to_string())
}
