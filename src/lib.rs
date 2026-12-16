use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Promise, Runtime, prelude::Opt};

pub const TYPES: &str = include_str!("nixmode.d.ts");
const PRELUDE: &str = include_str!("prelude.js");

/// Hosts the sandbox may reach, all read-only APIs.
const ALLOWED_HOSTS: &[&str] = &["search.nixos.org", "search.devbox.sh"];
/// Public credentials that search.nixos.org's own frontend ships.
const NIXOS_SEARCH_AUTH: &str = "Basic YVdWU0FMWHBadjpYOGdQSG56TDUyd0ZFZWt1eHNmUTljU2g=";

pub struct Limits {
    pub memory_bytes: usize,
    pub time: Duration,
    /// Response cache; `None` sends every request.
    pub cache: Option<Cache>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory_bytes: 256 << 20, time: Duration::from_secs(60), cache: None }
    }
}

/// Where HTTP responses are kept: one SQLite database, rows fresh for `ttl`.
/// Cache failures fall through to the network.
#[derive(Clone)]
pub struct Cache {
    pub path: PathBuf,
    pub ttl: Duration,
}

impl Cache {
    /// `cache.db` in `$NIXMODE_CACHE_DIR`, else `$XDG_CACHE_HOME/nixmode`, else `~/.cache/nixmode`; TTL one hour.
    pub fn from_env() -> Option<Cache> {
        let env = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let dir = env("NIXMODE_CACHE_DIR")
            .or_else(|| env("XDG_CACHE_HOME").map(|d| d.join("nixmode")))
            .or_else(|| env("HOME").map(|d| d.join(".cache/nixmode")))?;
        Some(Cache { path: dir.join("cache.db"), ttl: Duration::from_secs(3600) })
    }

    /// Opens the database and drops expired rows.
    fn open(&self) -> Option<Store> {
        let open = || -> rusqlite::Result<Store> {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let conn = rusqlite::Connection::open(&self.path)?;
            conn.busy_timeout(Duration::from_secs(5))?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS http (key TEXT PRIMARY KEY, body TEXT NOT NULL, stored_ms INTEGER NOT NULL);",
            )?;
            let store = Store { conn, ttl_ms: self.ttl.as_millis() as i64 };
            store.conn.execute("DELETE FROM http WHERE stored_ms < ?1", [now_ms() - store.ttl_ms])?;
            Ok(store)
        };
        open().ok()
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

struct Store {
    conn: rusqlite::Connection,
    ttl_ms: i64,
}

impl Store {
    fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT body FROM http WHERE key = ?1 AND stored_ms >= ?2",
                rusqlite::params![key, now_ms() - self.ttl_ms],
                |row| row.get(0),
            )
            .ok()
    }

    fn put(&self, key: &str, body: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO http (key, body, stored_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![key, body, now_ms()],
        );
    }
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    rest.split(['/', '?', '#']).next()
}

fn http(agent: &ureq::Agent, method: &str, url: &str, body: Option<String>) -> Result<Option<String>, String> {
    let host = host_of(url).ok_or_else(|| format!("only https URLs are allowed: {url}"))?;
    if !ALLOWED_HOSTS.contains(&host) {
        return Err(format!("host not allowed: {host}"));
    }
    let result = match method {
        "GET" => {
            let mut req = agent.get(url).header("accept", "application/json");
            if host == "search.nixos.org" {
                req = req.header("authorization", NIXOS_SEARCH_AUTH);
            }
            req.call()
        }
        "POST" => {
            let mut req = agent.post(url).header("content-type", "application/json");
            if host == "search.nixos.org" {
                req = req.header("authorization", NIXOS_SEARCH_AUTH);
            }
            req.send(body.unwrap_or_default())
        }
        _ => return Err(format!("method not allowed: {method}")),
    };
    match result {
        Ok(mut resp) => resp.body_mut().read_to_string().map(Some).map_err(|e| format!("{url}: {e}")),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(format!("{method} {url}: {e}")),
    }
}

fn exception_text<'js>(ctx: &Ctx<'js>, err: rquickjs::CaughtError<'js>) -> String {
    match err {
        rquickjs::CaughtError::Exception(e) => {
            let msg = e.message().unwrap_or_default();
            match e.stack() {
                Some(stack) if !stack.is_empty() => format!("{msg}\n{stack}"),
                _ => msg,
            }
        }
        rquickjs::CaughtError::Value(v) => {
            ctx.json_stringify(v).ok().flatten().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "thrown value".into())
        }
        rquickjs::CaughtError::Error(e) => e.to_string(),
    }
}

/// Runs `code` as the body of an async function and returns its result as JSON.
pub fn exec(code: &str, limits: &Limits) -> Result<String, String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(limits.memory_bytes);
    let deadline = Instant::now() + limits.time;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("nixmode")
        .build()
        .into();

    let wrapped = format!(
        "(async () => {{ const r = await (async () => {{\n{code}\n}})(); return JSON.stringify(r === undefined ? null : r); }})()"
    );

    let out = ctx.with(|ctx| -> Result<String, String> {
        let cache = limits.cache.as_ref().and_then(Cache::open);
        let host = Function::new(ctx.clone(), move |ctx: Ctx, method: String, url: String, body: Opt<String>| -> rquickjs::Result<Option<String>> {
            let key = format!("{method} {url}\n{}", body.0.as_deref().unwrap_or(""));
            if let Some(hit) = cache.as_ref().and_then(|c| c.get(&key)) {
                return Ok(Some(hit));
            }
            let resp = http(&agent, &method, &url, body.0).map_err(|m| Exception::throw_message(&ctx, &m))?;
            if let (Some(c), Some(text)) = (&cache, &resp) {
                c.put(&key, text);
            }
            Ok(resp)
        })
        .map_err(|e| e.to_string())?;
        ctx.globals().set("__http", host).map_err(|e| e.to_string())?;
        ctx.eval::<(), _>(PRELUDE).catch(&ctx).map_err(|e| format!("prelude: {}", exception_text(&ctx, e)))?;
        let promise: Promise = ctx.eval(wrapped).catch(&ctx).map_err(|e| exception_text(&ctx, e))?;
        let json: Option<String> = promise.finish().catch(&ctx).map_err(|e| exception_text(&ctx, e))?;
        // JSON.stringify yields undefined for a function or a symbol.
        Ok(json.unwrap_or_else(|| "null".into()))
    });
    if out.is_err() && Instant::now() > deadline {
        return Err(format!("time limit of {:?} exceeded", limits.time));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_parses_https_only() {
        assert_eq!(host_of("https://search.nixos.org/backend/x"), Some("search.nixos.org"));
        assert_eq!(host_of("https://search.devbox.sh?x=1"), Some("search.devbox.sh"));
        assert_eq!(host_of("http://search.nixos.org/"), None);
    }

    #[test]
    fn cache_round_trip_and_expiry() {
        let dir = std::env::temp_dir().join(format!("nixmode-test-{}", std::process::id()));
        let cache = Cache { path: dir.join("cache.db"), ttl: Duration::from_secs(60) };
        let store = cache.open().unwrap();
        assert_eq!(store.get("GET a"), None);
        store.put("GET a", "{\"x\":1}");
        assert_eq!(store.get("GET a").as_deref(), Some("{\"x\":1}"));
        assert_eq!(store.get("GET b"), None);
        std::thread::sleep(Duration::from_millis(10));
        let expired = Cache { ttl: Duration::ZERO, ..cache }.open().unwrap();
        assert_eq!(expired.get("GET a"), None);
        let rows: i64 = expired.conn.query_row("SELECT count(*) FROM http", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "open drops expired rows");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn http_refuses_before_any_request() {
        let agent = ureq::Agent::new_with_defaults();
        let err = |m, u| http(&agent, m, u, None).unwrap_err();
        assert!(err("GET", "https://example.com/").contains("host not allowed"));
        assert!(err("GET", "https://search.nixos.org.evil.com/").contains("host not allowed"));
        assert!(err("GET", "http://search.nixos.org/").contains("only https"));
        assert!(err("DELETE", "https://search.nixos.org/backend").contains("method not allowed"));
    }
}
