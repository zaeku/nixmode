//! Offline tests: the sandbox contract, without network access.

use std::time::Duration;

use nixmode::{Limits, exec};

fn run(code: &str) -> Result<String, String> {
    exec(code, &Limits::default())
}

#[test]
fn returns_value_as_json() {
    assert_eq!(
        run("return {a: [1, 'x', null]}").unwrap(),
        r#"{"a":[1,"x",null]}"#
    );
}

#[test]
fn no_return_prints_null() {
    assert_eq!(run("const x = 1;").unwrap(), "null");
    assert_eq!(run("return () => 1").unwrap(), "null");
}

#[test]
fn await_is_allowed() {
    assert_eq!(run("return await Promise.resolve(7)").unwrap(), "7");
}

#[test]
fn exposes_only_nix() {
    let out = run(
        "return [typeof fetch, typeof require, typeof process, typeof std, typeof os, typeof __http, typeof nix]",
    )
    .unwrap();
    assert_eq!(
        out,
        r#"["undefined","undefined","undefined","undefined","undefined","undefined","object"]"#
    );
}

#[test]
fn nix_is_frozen() {
    assert_eq!(run("return Object.isFrozen(nix)").unwrap(), "true");
}

#[test]
fn thrown_error_is_reported() {
    let err = run("throw new Error('boom')").unwrap_err();
    assert!(err.starts_with("boom"), "{err}");
}

#[test]
fn rejected_promise_is_reported() {
    let err = run("await Promise.reject(new Error('later'))").unwrap_err();
    assert!(err.starts_with("later"), "{err}");
}

#[test]
fn syntax_error_is_reported() {
    let err = run("return {").unwrap_err();
    assert!(
        err.to_lowercase().contains("syntax") || err.contains("expecting"),
        "{err}"
    );
}

#[test]
fn time_limit_stops_infinite_loop() {
    let limits = Limits {
        time: Duration::from_millis(200),
        ..Limits::default()
    };
    let err = exec("while (true) {}", &limits).unwrap_err();
    assert!(err.contains("time limit"), "{err}");
}

#[test]
fn memory_limit_stops_allocation() {
    let limits = Limits {
        memory_bytes: 16 << 20,
        ..Limits::default()
    };
    let err = exec(
        "const a = []; while (true) a.push('x'.repeat(1024));",
        &limits,
    )
    .unwrap_err();
    assert!(err.to_lowercase().contains("memory"), "{err}");
}

#[test]
fn types_declares_the_api() {
    for name in ["channels(", "packages:", "options:", "versions("] {
        assert!(nixmode::TYPES.contains(name), "{name}");
    }
}

#[test]
fn unknown_api_name_lists_the_known_ones() {
    let err = run("return nix.search('x')").unwrap_err();
    assert!(
        err.starts_with(
            "nix.search does not exist; nix has: channels, channel, packages, options, versions"
        ),
        "{err}"
    );
    let err = run("return nix.packages.find('x')").unwrap_err();
    assert!(err.contains("nix.packages has: search, get"), "{err}");
    assert!(err.contains("nixmode types"), "{err}");
}

#[test]
fn optional_probes_do_not_throw() {
    assert_eq!(
        run(
            "return [typeof nix.then, 'versions' in nix, JSON.stringify(Object.keys(nix.options))]"
        )
        .unwrap(),
        r#"["undefined",true,"[\"search\",\"get\"]"]"#
    );
}
