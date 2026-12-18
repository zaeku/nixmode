mod docs;
mod store;

use std::rc::Rc;
use std::time::{Duration, Instant};

pub use store::Cache;
use store::Store;

use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Promise, Runtime, prelude::Opt};

pub const TYPES: &str = include_str!("nixmode.d.ts");
const PRELUDE: &str = include_str!("prelude.js");

/// Hosts the sandbox may reach, all read-only APIs.
const ALLOWED_HOSTS: &[&str] = &[
    "search.nixos.org",
    "search.devbox.sh",
    "nix-community.github.io",
    "nix-darwin.github.io",
];
/// Public credentials that search.nixos.org's own frontend ships, as `user:password`.
const NIXOS_SEARCH_CREDENTIALS: &str = "aWVSALXpZv:X8gPHnzL52wFEekuxsfQ9cSh";

/// The `authorization` header for search.nixos.org: `$NIXMODE_SEARCH_AUTH` if set, else the frontend's.
fn search_auth() -> String {
    let creds = std::env::var("NIXMODE_SEARCH_AUTH")
        .ok()
        .filter(|v| !v.is_empty());
    basic_auth(creds.as_deref().unwrap_or(NIXOS_SEARCH_CREDENTIALS))
}

fn basic_auth(user_password: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(user_password)
    )
}

pub struct Limits {
    pub memory_bytes: usize,
    pub time: Duration,
    /// Response cache; `None` sends every request.
    pub cache: Option<Cache>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            memory_bytes: 256 << 20,
            time: Duration::from_secs(60),
            cache: None,
        }
    }
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    rest.split(['/', '?', '#']).next()
}

fn http(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    body: Option<String>,
) -> Result<Option<String>, String> {
    let host = host_of(url).ok_or_else(|| format!("only https URLs are allowed: {url}"))?;
    if !ALLOWED_HOSTS.contains(&host) {
        return Err(format!("host not allowed: {host}"));
    }
    if method != "GET" && method != "POST" {
        return Err(format!("method not allowed: {method}"));
    }
    let attempt = || -> Result<String, ureq::Error> {
        let mut resp = if method == "GET" {
            let mut req = agent.get(url).header("accept", "application/json");
            if host == "search.nixos.org" {
                req = req.header("authorization", search_auth());
            }
            req.call()?
        } else {
            let mut req = agent.post(url).header("content-type", "application/json");
            if host == "search.nixos.org" {
                req = req.header("authorization", search_auth());
            }
            req.send(body.clone().unwrap_or_default())?
        };
        resp.body_mut().read_to_string()
    };
    // One retry for a dropped connection or a timeout; HTTP error statuses are final.
    let result = match attempt() {
        Err(ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed) => {
            attempt()
        }
        r => r,
    };
    match result {
        Ok(text) => Ok(Some(text)),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(ureq::Error::StatusCode(401)) if host == "search.nixos.org" => Err(format!(
            "{method} {url}: 401 Unauthorized. search.nixos.org may have changed the \
             credentials its frontend uses; set NIXMODE_SEARCH_AUTH=user:password to override them."
        )),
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
        rquickjs::CaughtError::Value(v) => ctx
            .json_stringify(v)
            .ok()
            .flatten()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_else(|| "thrown value".into()),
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
        let store = Rc::new(
            limits
                .cache
                .as_ref()
                .and_then(Cache::open)
                .unwrap_or_else(Store::memory),
        );
        let (s, a) = (store.clone(), agent.clone());
        let http_fn = Function::new(
            ctx.clone(),
            move |ctx: Ctx,
                  method: String,
                  url: String,
                  body: Opt<String>|
                  -> rquickjs::Result<Option<String>> {
                let key = format!("{method} {url}\n{}", body.0.as_deref().unwrap_or(""));
                if let Some(hit) = s.get(&key) {
                    return Ok(Some(hit));
                }
                let resp = match http(&a, &method, &url, body.0) {
                    Ok(resp) => resp,
                    Err(m) => match s.get_stale(&key) {
                        Some((text, stored_ms)) => {
                            store::warn_stale(&m, stored_ms);
                            return Ok(Some(text));
                        }
                        None => return Err(Exception::throw_message(&ctx, &m)),
                    },
                };
                if let Some(text) = &resp {
                    s.put(&key, text);
                }
                Ok(resp)
            },
        )
        .map_err(|e| e.to_string())?;
        // __options(source, "get" | "search", nameOrQuery, limit) -> JSON
        let options_fn = Function::new(
            ctx.clone(),
            move |ctx: Ctx,
                  source: String,
                  op: String,
                  arg: String,
                  limit: Opt<i64>|
                  -> rquickjs::Result<String> {
                let run = || -> Result<serde_json::Value, String> {
                    // The manual is fetched without the HTTP cache: the parsed index replaces it.
                    store.ensure_options(&source, |url| http(&agent, "GET", url, None))?;
                    match op.as_str() {
                        "get" => store.option_get(&source, &arg),
                        _ => store.option_search(&source, &arg, limit.0.unwrap_or(20)),
                    }
                };
                run()
                    .map(|v| v.to_string())
                    .map_err(|m| Exception::throw_message(&ctx, &m))
            },
        )
        .map_err(|e| e.to_string())?;
        ctx.globals()
            .set("__options", options_fn)
            .map_err(|e| e.to_string())?;
        ctx.globals()
            .set("__http", http_fn)
            .map_err(|e| e.to_string())?;
        ctx.eval::<(), _>(PRELUDE)
            .catch(&ctx)
            .map_err(|e| format!("prelude: {}", exception_text(&ctx, e)))?;
        let promise: Promise = ctx
            .eval(wrapped)
            .catch(&ctx)
            .map_err(|e| exception_text(&ctx, e))?;
        let json: Option<String> = promise
            .finish()
            .catch(&ctx)
            .map_err(|e| exception_text(&ctx, e))?;
        // JSON.stringify yields undefined for a function or a symbol.
        Ok(json.unwrap_or_else(|| "null".into()))
    });
    if out.is_err() && Instant::now() > deadline {
        return Err(format!("time limit of {:?} exceeded", limits.time));
    }
    // At the limit QuickJS cannot allocate its out-of-memory error and throws null instead.
    if out.as_ref().is_err_and(|e| e == "null") {
        return Err(format!(
            "uncaught null: the memory limit of {} MiB was most likely exceeded",
            limits.memory_bytes >> 20
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_parses_https_only() {
        assert_eq!(
            host_of("https://search.nixos.org/backend/x"),
            Some("search.nixos.org")
        );
        assert_eq!(
            host_of("https://search.devbox.sh?x=1"),
            Some("search.devbox.sh")
        );
        assert_eq!(host_of("http://search.nixos.org/"), None);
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

    #[test]
    fn default_search_auth_is_the_frontend_header() {
        assert_eq!(
            basic_auth(NIXOS_SEARCH_CREDENTIALS),
            "Basic YVdWU0FMWHBadjpYOGdQSG56TDUyd0ZFZWt1eHNmUTljU2g="
        );
    }
}
