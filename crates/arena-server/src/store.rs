//! The server's index in SQLite (`data/arena.sqlite`): uploaded bots and seasons. Season
//! results stay in the league's own files under `data/seasons/<id>/`.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

pub fn open(path: &std::path::Path) -> Result<Connection, String> {
    let c = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    c.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS bots (
             id TEXT PRIMARY KEY, runtime TEXT NOT NULL, version TEXT NOT NULL,
             path TEXT NOT NULL, sha256 TEXT NOT NULL, size INTEGER NOT NULL,
             added TEXT NOT NULL, note TEXT NOT NULL DEFAULT '');
         CREATE TABLE IF NOT EXISTS seasons (
             id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'season',
             status TEXT NOT NULL, created TEXT NOT NULL, games INTEGER NOT NULL,
             done INTEGER NOT NULL DEFAULT 0, bots TEXT NOT NULL, config TEXT NOT NULL,
             seconds REAL, error TEXT);",
    )
    .map_err(|e| e.to_string())?;
    // a season that was running when the server stopped will not finish
    c.execute(
        "UPDATE seasons SET status = 'failed', error = 'the server stopped during the season' WHERE status IN ('queued', 'running')",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(c)
}

#[derive(Clone, Debug, Serialize)]
pub struct BotRow {
    pub id: String,
    pub runtime: String,
    pub version: String,
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub added: String,
    pub note: String,
}

pub fn bots(c: &Connection) -> Result<Vec<BotRow>, String> {
    let mut s = c
        .prepare(
            "SELECT id, runtime, version, path, sha256, size, added, note FROM bots ORDER BY added",
        )
        .map_err(|e| e.to_string())?;
    let rows = s
        .query_map([], |r| {
            Ok(BotRow {
                id: r.get(0)?,
                runtime: r.get(1)?,
                version: r.get(2)?,
                path: r.get(3)?,
                sha256: r.get(4)?,
                size: r.get::<_, i64>(5)? as u64,
                added: r.get(6)?,
                note: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

pub fn put_bot(c: &Connection, b: &BotRow) -> Result<(), String> {
    c.execute(
        "INSERT OR REPLACE INTO bots (id, runtime, version, path, sha256, size, added, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![b.id, b.runtime, b.version, b.path, b.sha256, b.size as i64, b.added, b.note],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_bot(c: &Connection, id: &str) -> Result<bool, String> {
    c.execute("DELETE FROM bots WHERE id = ?1", params![id])
        .map(|n| n > 0)
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Serialize)]
pub struct SeasonRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub created: String,
    pub games: u64,
    pub done: u64,
    pub bots: Vec<String>,
    #[serde(skip)]
    pub config: String,
    pub seconds: Option<f64>,
    pub error: Option<String>,
}

fn season_row(r: &rusqlite::Row) -> rusqlite::Result<SeasonRow> {
    let bots: String = r.get(7)?;
    Ok(SeasonRow {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        status: r.get(3)?,
        created: r.get(4)?,
        games: r.get::<_, i64>(5)? as u64,
        done: r.get::<_, i64>(6)? as u64,
        bots: serde_json::from_str(&bots).unwrap_or_default(),
        config: r.get(8)?,
        seconds: r.get(9)?,
        error: r.get(10)?,
    })
}

const SEASON_COLS: &str =
    "id, name, kind, status, created, games, done, bots, config, seconds, error";

pub fn seasons(c: &Connection) -> Result<Vec<SeasonRow>, String> {
    let mut s = c
        .prepare(&format!(
            "SELECT {SEASON_COLS} FROM seasons ORDER BY created DESC"
        ))
        .map_err(|e| e.to_string())?;
    let rows = s.query_map([], season_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

pub fn season(c: &Connection, id: &str) -> Result<Option<SeasonRow>, String> {
    c.query_row(
        &format!("SELECT {SEASON_COLS} FROM seasons WHERE id = ?1"),
        params![id],
        season_row,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn put_season(c: &Connection, s: &SeasonRow) -> Result<(), String> {
    c.execute(
        &format!("INSERT OR REPLACE INTO seasons ({SEASON_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
        params![
            s.id,
            s.name,
            s.kind,
            s.status,
            s.created,
            s.games as i64,
            s.done as i64,
            serde_json::to_string(&s.bots).unwrap_or_default(),
            s.config,
            s.seconds,
            s.error
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn season_progress(c: &Connection, id: &str, status: &str, done: u64) -> Result<(), String> {
    c.execute(
        "UPDATE seasons SET status = ?2, done = ?3 WHERE id = ?1",
        params![id, status, done as i64],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn season_end(
    c: &Connection,
    id: &str,
    status: &str,
    seconds: Option<f64>,
    error: Option<&str>,
) -> Result<(), String> {
    c.execute(
        "UPDATE seasons SET status = ?2, seconds = ?3, error = ?4, done = CASE WHEN ?2 = 'done' THEN games ELSE done END WHERE id = ?1",
        params![id, status, seconds, error],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
