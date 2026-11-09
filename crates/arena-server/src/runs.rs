//! Training runs: directories holding the trainer's `log.jsonl` (one JSON record per PPO
//! iteration), `config.json` and checkpoints with their `.policy` twins. The server only
//! reads these files; once a second it looks at the size of each watched log and sends the
//! new lines to the web app, so a run being monitored trains exactly as fast as one that
//! is not (plan: 实时刷新不影响训练吞吐).

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as UrlPath, Query, State};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

use crate::api::{mtime_ms, not_found, ApiResult, App, Shared};

/// Where runs are looked for when no `--runs` is given: `~/rico-runs` of WSL's root and of
/// every WSL home directory, reachable from Windows (the trainer runs in WSL); the local
/// `~/rico-runs` elsewhere; and `data/runs`.
pub fn default_roots(data: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(windows) {
        for distro in ["Ubuntu-24.04", "Ubuntu"] {
            let wsl = PathBuf::from(format!(r"\\wsl.localhost\{distro}"));
            let mut homes = vec![wsl.join("root")];
            if let Ok(rd) = std::fs::read_dir(wsl.join("home")) {
                homes.extend(rd.flatten().map(|e| e.path()));
            }
            for h in homes {
                let p = h.join("rico-runs");
                if p.is_dir() {
                    out.push(p);
                }
            }
            if !out.is_empty() {
                break;
            }
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home).join("rico-runs");
        if p.is_dir() {
            out.push(p);
        }
    }
    out.push(data.join("runs"));
    out
}

pub struct Run {
    pub name: String,
    pub dir: PathBuf,
    /// `.policy` files in the run directory.
    pub checkpoints: Vec<String>,
}

/// Every run under the roots: a subdirectory with a `log.jsonl`.
pub fn discover(app: &App) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for root in &app.cfg.runs {
        let Ok(rd) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("log.jsonl").is_file())
            .collect();
        dirs.sort();
        for dir in dirs {
            let mut name = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if out.iter().any(|r| r.name == name) {
                name = format!("{name}-{}", out.len());
            }
            let mut checkpoints: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|f| f.ends_with(".policy"))
                        .collect()
                })
                .unwrap_or_default();
            checkpoints.sort();
            out.push(Run {
                name,
                dir,
                checkpoints,
            });
        }
    }
    out
}

fn find(app: &App, name: &str) -> Option<Run> {
    discover(app).into_iter().find(|r| r.name == name)
}

/// Lines in a log, counting only the bytes appended since the last count (the logs sit on
/// WSL's network share and can be tens of megabytes).
fn count_lines(app: &App, path: &Path) -> usize {
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    let mut cache = app.line_counts.lock().unwrap();
    let (from, mut lines) = match cache.get(path) {
        Some(&(counted, lines)) if counted <= size => (counted, lines),
        _ => (0, 0),
    };
    if from < size {
        let Ok(mut f) = std::fs::File::open(path) else {
            return lines;
        };
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(from)).is_err()
            || f.take(size - from).read_to_end(&mut buf).is_err()
        {
            return lines;
        }
        lines += buf.iter().filter(|&&c| c == b'\n').count();
    }
    cache.insert(path.to_path_buf(), (size, lines));
    lines
}

/// The last non-empty line of a file, reading only its tail.
fn last_line(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(64 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    s.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::to_owned)
}

#[derive(Serialize)]
pub struct RunInfo {
    name: String,
    root: String,
    updated: u64,
    records: usize,
    last: Value,
    checkpoints: Vec<String>,
    config: Value,
}

pub async fn list(State(app): State<Shared>) -> ApiResult<Json<Vec<RunInfo>>> {
    let out = tokio::task::spawn_blocking(move || {
        let mut v: Vec<RunInfo> = discover(&app)
            .into_iter()
            .map(|r| {
                let log = r.dir.join("log.jsonl");
                let records = count_lines(&app, &log);
                RunInfo {
                    root: r
                        .dir
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    updated: mtime_ms(&log),
                    records,
                    last: last_line(&log)
                        .and_then(|l| serde_json::from_str(&l).ok())
                        .unwrap_or(Value::Null),
                    config: std::fs::read_to_string(r.dir.join("config.json"))
                        .ok()
                        .and_then(|t| serde_json::from_str(&t).ok())
                        .unwrap_or(Value::Null),
                    checkpoints: r.checkpoints,
                    name: r.name,
                }
            })
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.updated));
        v
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(Json(out))
}

/// Complete lines of a log from line `from`: (records, number of complete lines).
fn read_from(path: &Path, from: usize) -> Result<(Vec<Value>, usize), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let complete = if text.ends_with('\n') {
        text.as_str()
    } else {
        text.rsplit_once('\n').map_or("", |(a, _)| a)
    };
    let lines: Vec<&str> = complete.lines().collect();
    let records = lines
        .iter()
        .skip(from)
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    Ok((records, lines.len()))
}

pub async fn log(
    State(app): State<Shared>,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let from: usize = q.get("from").and_then(|v| v.parse().ok()).unwrap_or(0);
    let run = find(&app, &name).ok_or_else(|| not_found("没有这个训练"))?;
    let (records, next) = read_from(&run.dir.join("log.jsonl"), from)?;
    Ok(Json(json!({ "records": records, "next": next })))
}

pub async fn checkpoints(
    State(app): State<Shared>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<Json<Vec<Value>>> {
    let run = find(&app, &name).ok_or_else(|| not_found("没有这个训练"))?;
    let out = tokio::task::spawn_blocking(move || {
        run.checkpoints
            .iter()
            .map(|f| {
                let p = run.dir.join(f);
                let meta = std::fs::read(&p)
                    .ok()
                    .and_then(|b| arena_policy::Policy::decode(&b).ok())
                    .and_then(|pol| serde_json::from_str::<Value>(&pol.meta).ok())
                    .unwrap_or(Value::Null);
                let stem = Path::new(f)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                json!({
                    "file": f,
                    "bot": format!("{}:{stem}", run.name),
                    "meta": meta,
                    "size": std::fs::metadata(&p).map_or(0, |m| m.len()),
                    "updated": mtime_ms(&p),
                })
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(Json(out))
}

/// Complete lines appended after byte `offset`: (records, lines read, new offset).
fn read_tail(path: &Path, offset: u64) -> Result<(Vec<Value>, usize, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let Some(end) = buf.iter().rposition(|&c| c == b'\n') else {
        return Ok((Vec::new(), 0, offset));
    };
    let text = String::from_utf8_lossy(&buf[..=end]);
    let lines: Vec<&str> = text.lines().collect();
    let records = lines
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    Ok((records, lines.len(), offset + end as u64 + 1))
}

/// Once a second: new lines of every watched run's log go to its subscribers. Only the
/// bytes appended since the last look are read.
pub fn start_watcher(app: Arc<App>) {
    tokio::spawn(async move {
        // per run: complete lines so far and the byte offset after them
        let mut seen: HashMap<String, (usize, u64)> = HashMap::new();
        let mut sizes: HashMap<String, u64> = HashMap::new();
        // where each watched run's log is, looked up once
        let mut paths: HashMap<String, PathBuf> = HashMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let watched: Vec<String> = app
                .watched
                .lock()
                .unwrap()
                .iter()
                .filter(|(t, n)| **n > 0 && t.starts_with("run:"))
                .map(|(t, _)| t[4..].to_string())
                .collect();
            seen.retain(|k, _| watched.contains(k));
            sizes.retain(|k, _| watched.contains(k));
            paths.retain(|k, _| watched.contains(k));
            for name in watched {
                let path = match paths.get(&name) {
                    Some(p) => p.clone(),
                    None => {
                        let app2 = app.clone();
                        let name2 = name.clone();
                        let Ok(Some(p)) = tokio::task::spawn_blocking(move || {
                            find(&app2, &name2).map(|r| r.dir.join("log.jsonl"))
                        })
                        .await
                        else {
                            continue;
                        };
                        paths.insert(name.clone(), p.clone());
                        p
                    }
                };
                let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                if sizes.get(&name) == Some(&size) {
                    continue;
                }
                sizes.insert(name.clone(), size);
                let Some(&(lines, offset)) = seen.get(&name) else {
                    // first look: start after what is there now, and say how many lines that
                    // is, so a page that read the log a moment earlier reads what it missed
                    if let Ok((_, n, end)) = read_tail(&path, 0) {
                        seen.insert(name.clone(), (n, end));
                        app.push(
                            Some(format!("run:{name}")),
                            json!({ "type": "log", "run": name, "records": [], "next": n }),
                        );
                    }
                    continue;
                };
                if let Ok((records, n, end)) = read_tail(&path, offset) {
                    let next = lines + n;
                    seen.insert(name.clone(), (next, end));
                    if !records.is_empty() {
                        app.push(
                            Some(format!("run:{name}")),
                            json!({ "type": "log", "run": name, "records": records, "next": next }),
                        );
                    }
                }
            }
        }
    });
}
