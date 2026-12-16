//! Offline tests of the nixmode binary: arguments, stdin, exit codes and
//! where the cache goes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("nixmode-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs nixmode with `args` and `stdin`, its cache variables pointed into `home`.
fn nixmode(args: &[&str], stdin: &str, home: &Path, cache_dir: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nixmode"));
    cmd.args(args)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("xdg"))
        .env_remove("NIXMODE_CACHE_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cache_dir {
        cmd.env("NIXMODE_CACHE_DIR", dir);
    }
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn types_prints_the_declarations() {
    let home = TempDir::new("types");
    let out = nixmode(&["types"], "", &home.0, None);
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), nixmode::TYPES);
}

#[test]
fn exec_runs_the_program_on_stdin() {
    let home = TempDir::new("exec");
    let out = nixmode(&["exec"], "return {sum: 1 + 2}", &home.0, None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "{\"sum\":3}\n");
}

#[test]
fn exec_reports_errors_on_stderr() {
    let home = TempDir::new("error");
    let out = nixmode(&["exec"], "throw new Error('boom')", &home.0, None);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .starts_with("nixmode: boom")
    );
}

#[test]
fn unknown_arguments_print_usage() {
    let home = TempDir::new("usage");
    for args in [&[][..], &["help"], &["exec", "extra"]] {
        let out = nixmode(args, "", &home.0, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8(out.stderr).unwrap().starts_with("usage:"),
            "{args:?}"
        );
    }
}

#[test]
fn cache_goes_to_nixmode_cache_dir() {
    let home = TempDir::new("cachedir");
    let dir = home.0.join("explicit");
    let out = nixmode(&["exec"], "return 1", &home.0, Some(&dir));
    assert!(out.status.success());
    assert!(dir.join("cache.db").is_file());
    assert!(!home.0.join("xdg/nixmode").exists());
}

#[test]
fn cache_falls_back_to_xdg_cache_home_when_unset_or_empty() {
    let home = TempDir::new("xdg");
    for dir in [None, Some(Path::new(""))] {
        let out = nixmode(&["exec"], "return 1", &home.0, dir);
        assert!(out.status.success());
        assert!(home.0.join("xdg/nixmode/cache.db").is_file(), "{dir:?}");
        std::fs::remove_dir_all(home.0.join("xdg")).unwrap();
    }
}
