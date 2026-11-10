//! Seasons created from the web app, played one at a time on a worker thread through the
//! league (`arena_league::season::run_with`). Each season's files go to
//! `data/seasons/<id>/` exactly as `arena-league run` writes them, so
//! `arena-league verify data/seasons/<id>` checks them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use arena_league::season::{schedule, SeasonConfig};
use arena_league::{report, season};
use axum::extract::{Path as UrlPath, Query, State};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{bad, bytes_response, not_found, now_string, ApiResult, App, Shared};
use crate::{bots, store};

#[derive(Deserialize)]
pub struct CreateBody {
    pub name: String,
    pub bots: Vec<String>,
    #[serde(default)]
    pub duel: Option<Value>,
    #[serde(default)]
    pub ffa: Option<Value>,
    #[serde(default)]
    pub budget_us: Option<Value>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// A season's folder. Ids come from `new_id`; one from a URL that could leave
/// `data/seasons` (`..`, a separator) names no season (M7 security review).
fn season_dir(app: &App, id: &str) -> PathBuf {
    let id = crate::api::safe_name(id).unwrap_or_else(|| "-not-a-season-".into());
    app.cfg.data.join("seasons").join(id)
}

fn new_id() -> String {
    let t = now_string(); // 2026-11-09T12:34:56Z
    let compact: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(
        "s{}-{}-{:04x}",
        &compact[2..8],
        &compact[8..14],
        nanos & 0xffff
    )
}

/// The league configuration for a request: bots resolved to their files, runtime paths
/// absolute so the season runs the same from any working directory.
fn config(app: &App, body: &CreateBody) -> Result<SeasonConfig, String> {
    if body.bots.len() < 2 {
        return Err("至少选两个 bot".into());
    }
    let known = bots::all(app);
    let mut entries = Vec::new();
    for id in &body.bots {
        let b = known
            .iter()
            .find(|b| &b.id == id)
            .ok_or_else(|| format!("没有这个 bot：{id}"))?;
        if !b.available {
            return Err(format!("{id} 不可用：{}", b.reason));
        }
        entries.push(b.entry());
    }
    let root = &app.cfg.root;
    let mut v = json!({
        "name": body.name,
        "seed": body.seed.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs())),
        "bots": entries,
        "js_worker": root.join("runtime/js/worker.mjs"),
        "python_sdk": root.join("sdk/python"),
    });
    if let Some(d) = &body.duel {
        v["duel"] = d.clone();
    }
    if let Some(f) = &body.ffa {
        v["ffa"] = f.clone();
    }
    if let Some(b) = &body.budget_us {
        v["budget_us"] = b.clone();
    }
    let cfg: SeasonConfig = serde_json::from_value(v).map_err(|e| format!("赛季设置无效：{e}"))?;
    if cfg.duel.is_none() && cfg.ffa.is_none() {
        return Err("1v1 和混战至少选一种".into());
    }
    if cfg.ffa.is_some() && cfg.bots.len() < 4 {
        return Err("混战需要至少 4 个 bot".into());
    }
    Ok(cfg)
}

pub async fn create(
    State(app): State<Shared>,
    Json(body): Json<CreateBody>,
) -> ApiResult<Json<store::SeasonRow>> {
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(bad("赛季名称 1～60 个字"));
    }
    let app2 = app.clone();
    let row = tokio::task::spawn_blocking(move || -> ApiResult<store::SeasonRow> {
        let cfg = config(&app2, &body).map_err(bad)?;
        let games = schedule(&cfg).len() as u64;
        if games == 0 {
            return Err(bad("这个设置排不出任何对局"));
        }
        if games > 200_000 {
            return Err(bad(format!("{games} 局太多了（上限 200,000）")));
        }
        let row = store::SeasonRow {
            id: new_id(),
            name: body.name.trim().to_string(),
            kind: body.kind.clone().unwrap_or_else(|| "season".into()),
            status: "queued".into(),
            created: now_string(),
            games,
            done: 0,
            bots: body.bots.clone(),
            config: serde_json::to_string(&cfg).map_err(|e| e.to_string())?,
            seconds: None,
            error: None,
        };
        store::put_season(&app2.db.lock().unwrap(), &row)?;
        Ok(row)
    })
    .await
    .map_err(|e| e.to_string())??;
    push_state(&app, &row.id, "queued", 0, row.games, None);
    if let Some(q) = app.queue.lock().unwrap().as_ref() {
        let _ = q.send(row.id.clone());
    }
    Ok(Json(row))
}

fn push_state(app: &App, id: &str, status: &str, done: u64, games: u64, error: Option<&str>) {
    app.push(
        None,
        json!({ "type": "season", "id": id, "status": status, "done": done, "games": games, "error": error }),
    );
}

/// Plays queued seasons one after another, each with every core.
pub fn start_worker(app: Arc<App>) {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    *app.queue.lock().unwrap() = Some(tx);
    std::thread::Builder::new()
        .name("seasons".into())
        .spawn(move || {
            for id in rx {
                play(&app, &id);
            }
        })
        .expect("season thread");
}

fn play(app: &App, id: &str) {
    let Ok(Some(row)) = store::season(&app.db.lock().unwrap(), id) else {
        return;
    };
    let fail = |e: String| {
        let _ = store::season_end(&app.db.lock().unwrap(), id, "failed", None, Some(&e));
        push_state(app, id, "failed", 0, row.games, Some(&e));
    };
    let cfg: SeasonConfig = match serde_json::from_str(&row.config) {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };
    let _ = store::season_progress(&app.db.lock().unwrap(), id, "running", 0);
    push_state(app, id, "running", 0, row.games, None);
    let out = season_dir(app, id);
    let started = Instant::now();
    let last = std::sync::Mutex::new((Instant::now(), 0usize));
    let result = season::run_with(&cfg, &app.cfg.root, &out, &|done, total| {
        let mut l = last.lock().unwrap();
        // the database and the web app hear about it about twice a second
        if done != l.1 && (l.0.elapsed().as_millis() >= 450 || done == total) {
            *l = (Instant::now(), done);
            let _ = store::season_progress(&app.db.lock().unwrap(), id, "running", done as u64);
            push_state(app, id, "running", done as u64, total as u64, None);
        }
    });
    let finished = result.and_then(|done| {
        let r = report::build(&cfg, &done.games, done.seconds, done.threads);
        std::fs::write(
            out.join("ratings.json"),
            serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(out.join("report.md"), report::markdown(&r)).map_err(|e| e.to_string())?;
        Ok(done.seconds)
    });
    match finished {
        Ok(seconds) => {
            let _ = store::season_end(&app.db.lock().unwrap(), id, "done", Some(seconds), None);
            push_state(app, id, "done", row.games, row.games, None);
            eprintln!(
                "season {id}: {} games in {:.1} s",
                row.games,
                started.elapsed().as_secs_f64()
            );
        }
        Err(e) => fail(e),
    }
}

pub async fn list(State(app): State<Shared>) -> ApiResult<Json<Vec<store::SeasonRow>>> {
    Ok(Json(store::seasons(&app.db.lock().unwrap())?))
}

pub async fn detail(
    State(app): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let row =
        store::season(&app.db.lock().unwrap(), &id)?.ok_or_else(|| not_found("没有这个赛季"))?;
    let dir = season_dir(&app, &id);
    let ratings: Value = std::fs::read_to_string(dir.join("ratings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let config: Value = serde_json::from_str(&row.config).unwrap_or(Value::Null);
    let mut v = serde_json::to_value(&row).map_err(|e| e.to_string())?;
    v["config"] = config;
    v["ratings"] = ratings;
    Ok(Json(v))
}

/// `GET /api/seasons/<id>/games?offset=&limit=`: records from `games.jsonl`, without the
/// per-seat statistics and bot logs.
pub async fn games(
    State(app): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let offset: usize = q.get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let limit: usize = q
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .min(1000);
    let text = std::fs::read_to_string(season_dir(&app, &id).join("games.jsonl"))
        .map_err(|_| not_found("这个赛季还没有对局记录"))?;
    let total = text.lines().count();
    let games: Vec<Value> = text
        .lines()
        .skip(offset)
        .take(limit)
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|mut g| {
            if let Some(o) = g.as_object_mut() {
                o.remove("stats");
                o.remove("logs");
            }
            g
        })
        .collect();
    Ok(Json(json!({ "total": total, "games": games })))
}

pub async fn replay(
    State(app): State<Shared>,
    UrlPath((id, index)): UrlPath<(String, u32)>,
) -> ApiResult<Response> {
    let path = season_dir(&app, &id).join("replays.bin");
    let bytes = tokio::task::spawn_blocking(move || season::read_replay(&path, index))
        .await
        .map_err(|e| e.to_string())?
        .map_err(not_found)?;
    Ok(bytes_response(bytes))
}
