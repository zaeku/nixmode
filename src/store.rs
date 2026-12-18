//! One SQLite database: the HTTP response cache and the option index of the
//! manuals that have no search API.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::docs::{self, DocOption};

/// Where the database lives; rows are fresh for `ttl`, and stand in for a failed fetch for seven days.
#[derive(Clone)]
pub struct Cache {
    pub path: PathBuf,
    pub ttl: Duration,
}

const TTL: Duration = Duration::from_secs(3600);
const STALE_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

impl Cache {
    /// `cache.db` in `$NIXMODE_CACHE_DIR`, else `$XDG_CACHE_HOME/nixmode`, else `~/.cache/nixmode`; TTL one hour.
    pub fn from_env() -> Option<Cache> {
        let env = |k| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = env("NIXMODE_CACHE_DIR")
            .or_else(|| env("XDG_CACHE_HOME").map(|d| d.join("nixmode")))
            .or_else(|| env("HOME").map(|d| d.join(".cache/nixmode")))?;
        Some(Cache {
            path: dir.join("cache.db"),
            ttl: TTL,
        })
    }

    /// Opens the database and drops rows too old to stand in for a fetch; `None` when it cannot be opened.
    pub(crate) fn open(&self) -> Option<Store> {
        let open = || -> rusqlite::Result<Store> {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let conn = Connection::open(&self.path)?;
            conn.busy_timeout(Duration::from_secs(5))?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            Store::init(conn, self.ttl)
        };
        open().ok()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn stale_cutoff() -> i64 {
    now_ms() - STALE_FOR.as_millis() as i64
}

/// Says on stderr that `error` was answered with data stored at `stored_ms`.
pub(crate) fn warn_stale(error: &str, stored_ms: i64) {
    let min = (now_ms() - stored_ms) / 60_000;
    eprintln!(
        "nixmode: {error}; using cached data from {}h {}m ago",
        min / 60,
        min % 60
    );
}

/// Manuals indexed into the `options` table, by the source name the API uses.
pub(crate) const OPTION_SOURCES: &[(&str, &str)] = &[
    (
        "home-manager",
        "https://nix-community.github.io/home-manager/print.html",
    ),
    (
        "darwin",
        "https://nix-darwin.github.io/nix-darwin/manual/index.html",
    ),
];

pub(crate) struct Store {
    pub(crate) conn: Connection,
    ttl_ms: i64,
}

impl Store {
    /// A database that lives for this process only.
    pub(crate) fn memory() -> Store {
        Store::init(Connection::open_in_memory().expect("in-memory SQLite"), TTL)
            .expect("in-memory schema")
    }

    fn init(conn: Connection, ttl: Duration) -> rusqlite::Result<Store> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS http (key TEXT PRIMARY KEY, body TEXT NOT NULL, stored_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS option_sources (source TEXT PRIMARY KEY, stored_ms INTEGER NOT NULL);
             CREATE VIRTUAL TABLE IF NOT EXISTS options USING fts5(
               source UNINDEXED, name, type UNINDEXED, dflt UNINDEXED, example UNINDEXED, description, declared UNINDEXED);",
        )?;
        let store = Store {
            conn,
            ttl_ms: ttl.as_millis() as i64,
        };
        store
            .conn
            .execute("DELETE FROM http WHERE stored_ms < ?1", [stale_cutoff()])?;
        Ok(store)
    }

    fn cutoff(&self) -> i64 {
        now_ms() - self.ttl_ms
    }

    pub(crate) fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT body FROM http WHERE key = ?1 AND stored_ms >= ?2",
                params![key, self.cutoff()],
                |row| row.get(0),
            )
            .ok()
    }

    /// The stored body for `key` however old it is, with the time it was stored.
    pub(crate) fn get_stale(&self, key: &str) -> Option<(String, i64)> {
        self.conn
            .query_row(
                "SELECT body, stored_ms FROM http WHERE key = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()
    }

    pub(crate) fn put(&self, key: &str, body: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO http (key, body, stored_ms) VALUES (?1, ?2, ?3)",
            params![key, body, now_ms()],
        );
    }

    /// Makes sure `source` is indexed and fresh, fetching its manual with `fetch` when not.
    pub(crate) fn ensure_options(
        &self,
        source: &str,
        fetch: impl FnOnce(&str) -> Result<Option<String>, String>,
    ) -> Result<(), String> {
        let sql_err = |e: rusqlite::Error| format!("option index: {e}");
        let url = OPTION_SOURCES
            .iter()
            .find(|(s, _)| *s == source)
            .map(|(_, u)| *u)
            .ok_or_else(|| {
                let known: Vec<_> = OPTION_SOURCES.iter().map(|(s, _)| *s).collect();
                format!(
                    "unknown option source \"{source}\"; known: nixos, {}",
                    known.join(", ")
                )
            })?;
        let stored: Option<i64> = self
            .conn
            .query_row(
                "SELECT stored_ms FROM option_sources WHERE source = ?1",
                [source],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        if stored.is_some_and(|t| t >= self.cutoff()) {
            return Ok(());
        }
        let html = match fetch(url).and_then(|r| r.ok_or_else(|| format!("{url}: not found"))) {
            Ok(html) => html,
            Err(e) => match stored {
                Some(t) if t >= stale_cutoff() => {
                    warn_stale(&e, t);
                    return Ok(());
                }
                _ => return Err(e),
            },
        };
        let opts = docs::parse(&html);
        if opts.is_empty() {
            return Err(format!(
                "{url}: no options found; the manual's markup may have changed"
            ));
        }
        self.replace_options(source, &opts).map_err(sql_err)
    }

    fn replace_options(&self, source: &str, opts: &[DocOption]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM options WHERE source = ?1", [source])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO options (source, name, type, dflt, example, description, declared) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for o in opts {
                insert.execute(params![
                    source,
                    o.name,
                    o.r#type,
                    o.default,
                    o.example,
                    o.description,
                    o.declared
                ])?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO option_sources (source, stored_ms) VALUES (?1, ?2)",
            params![source, now_ms()],
        )?;
        tx.commit()
    }

    const COLUMNS: &str = "name, type, dflt, example, description, declared";

    fn row_to_json(row: &rusqlite::Row) -> rusqlite::Result<Value> {
        Ok(json!({
            "name": row.get::<_, String>(0)?,
            "type": row.get::<_, Option<String>>(1)?,
            "default": row.get::<_, Option<String>>(2)?,
            "example": row.get::<_, Option<String>>(3)?,
            "description": row.get::<_, String>(4)?,
            "declaredBy": row.get::<_, Option<String>>(5)?,
        }))
    }

    pub(crate) fn option_get(&self, source: &str, name: &str) -> Result<Value, String> {
        let sql = format!(
            "SELECT {} FROM options WHERE source = ?1 AND name = ?2",
            Self::COLUMNS
        );
        let row = self
            .conn
            .query_row(&sql, params![source, name], Self::row_to_json)
            .optional();
        row.map(|r| r.unwrap_or(Value::Null))
            .map_err(|e| format!("option index: {e}"))
    }

    /// Exact name first, then names below it as a path (`q.` prefix), then
    /// any name prefix, name substring, and description matches; ties go to
    /// the shorter name.
    pub(crate) fn option_search(
        &self,
        source: &str,
        query: &str,
        limit: i64,
    ) -> Result<Value, String> {
        let q = query.trim().to_lowercase();
        // Each word becomes a quoted FTS5 string, so no query syntax reaches MATCH.
        let fts: Vec<String> = q
            .split_whitespace()
            .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
            .collect();
        let sql = format!(
            "SELECT {cols},
               CASE WHEN lower(name) = ?2 THEN 0
                    WHEN substr(lower(name), 1, length(?2) + 1) = ?2 || '.' THEN 1
                    WHEN substr(lower(name), 1, length(?2)) = ?2 THEN 2
                    WHEN instr(lower(name), ?2) > 0 THEN 3
                    ELSE 4 END AS tier
             FROM options
             WHERE source = ?1 AND (instr(lower(name), ?2) > 0
                    OR rowid IN (SELECT rowid FROM options WHERE options MATCH ?3))
             ORDER BY tier, length(name), name
             LIMIT ?4",
            cols = Self::COLUMNS
        );
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| format!("option index: {e}"))?;
        let rows = stmt
            .query_map(params![source, q, fts.join(" "), limit], Self::row_to_json)
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|e| format!("option index: {e}"))?;
        Ok(Value::Array(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trip_and_expiry() {
        let dir = std::env::temp_dir().join(format!("nixmode-test-{}", std::process::id()));
        let cache = Cache {
            path: dir.join("cache.db"),
            ttl: Duration::from_secs(60),
        };
        let store = cache.open().unwrap();
        assert_eq!(store.get("GET a"), None);
        store.put("GET a", "{\"x\":1}");
        assert_eq!(store.get("GET a").as_deref(), Some("{\"x\":1}"));
        assert_eq!(store.get("GET b"), None);
        std::thread::sleep(Duration::from_millis(10));
        let expired = Cache {
            ttl: Duration::ZERO,
            ..cache
        }
        .open()
        .unwrap();
        assert_eq!(expired.get("GET a"), None);
        assert_eq!(
            expired.get_stale("GET a").map(|(b, _)| b).as_deref(),
            Some("{\"x\":1}"),
            "an expired row still stands in for a failed fetch"
        );
        expired
            .conn
            .execute("UPDATE http SET stored_ms = ?1", [stale_cutoff() - 1])
            .unwrap();
        let reopened = Cache {
            path: dir.join("cache.db"),
            ttl: Duration::ZERO,
        }
        .open()
        .unwrap();
        assert_eq!(
            reopened.get_stale("GET a"),
            None,
            "open drops rows older than STALE_FOR"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn opt(name: &str, description: &str) -> DocOption {
        DocOption {
            name: name.into(),
            description: description.into(),
            ..Default::default()
        }
    }

    fn indexed() -> Store {
        let store = Store::memory();
        store
            .replace_options(
                "home-manager",
                &[
                    opt("programs.git.enable", "Whether to enable Git."),
                    opt("programs.git.extraConfig", "Extra git configuration."),
                    opt("programs.gitui.enable", "Whether to enable gitui."),
                    opt("programs.lazygit.enable", "Whether to enable lazygit."),
                    opt(
                        "programs.zsh.enable",
                        "Whether to enable zsh. Uses git prompt.",
                    ),
                    opt(
                        "services.gpg-agent.enable",
                        "Whether to enable GnuPG private key agent.",
                    ),
                ],
            )
            .unwrap();
        store
    }

    fn names(v: Value) -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|o| o["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn search_ranks_exact_then_path_then_prefix_then_substring_then_description() {
        let s = indexed();
        assert_eq!(
            names(s.option_search("home-manager", "programs.git", 10).unwrap()),
            [
                "programs.git.enable",
                "programs.git.extraConfig",
                "programs.gitui.enable"
            ]
        );
        assert_eq!(
            names(s.option_search("home-manager", "git", 10).unwrap()),
            [
                "programs.git.enable",
                "programs.gitui.enable",
                "programs.lazygit.enable",
                "programs.git.extraConfig",
                "programs.zsh.enable"
            ]
        );
        assert_eq!(
            names(
                s.option_search("home-manager", "programs.git.enable", 1)
                    .unwrap()
            ),
            ["programs.git.enable"]
        );
    }

    #[test]
    fn search_takes_fts_syntax_as_plain_words() {
        let s = indexed();
        for q in ["\"", "git OR", "NEAR(", "*", "gpg-agent"] {
            assert!(s.option_search("home-manager", q, 10).is_ok(), "{q}");
        }
        assert_eq!(
            names(s.option_search("home-manager", "gpg-agent", 10).unwrap()),
            ["services.gpg-agent.enable"]
        );
    }

    #[test]
    fn search_is_scoped_to_source() {
        let s = indexed();
        assert_eq!(s.option_search("darwin", "git", 10).unwrap(), json!([]));
    }

    #[test]
    fn get_is_exact() {
        let s = indexed();
        assert_eq!(
            s.option_get("home-manager", "programs.git.enable").unwrap()["description"],
            "Whether to enable Git."
        );
        assert_eq!(
            s.option_get("home-manager", "programs.git").unwrap(),
            Value::Null
        );
    }

    #[test]
    fn ensure_options_fetches_once_while_fresh() {
        let s = Store::memory();
        let page = r#"<h2 id="opt-a.b">a.b</h2><p>Desc.</p><p><em>Type:</em> boolean</p>"#;
        let mut calls = 0;
        s.ensure_options("darwin", |_| {
            calls += 1;
            Ok(Some(page.into()))
        })
        .unwrap();
        s.ensure_options("darwin", |_| panic!("fresh index must not refetch"))
            .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(s.option_get("darwin", "a.b").unwrap()["type"], "boolean");
    }

    #[test]
    fn ensure_options_rejects_unknown_source_and_empty_manual() {
        let s = Store::memory();
        assert!(
            s.ensure_options("nixvim", |_| unreachable!())
                .unwrap_err()
                .contains("unknown option source")
        );
        let err = s
            .ensure_options("darwin", |_| Ok(Some("<html></html>".into())))
            .unwrap_err();
        assert!(err.contains("no options found"), "{err}");
        // A failed load is not recorded, so the next call tries again.
        assert!(
            s.ensure_options("darwin", |_| Err("offline".into()))
                .unwrap_err()
                .contains("offline")
        );
    }
}
