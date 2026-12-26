//! Live tests against search.nixos.org and NixHub.
//! Run with `cargo test -- --ignored`. Upstream data changes, so these check
//! shape and well-known entries, not exact versions.

use nixmode::{Limits, exec};
use serde_json::Value;

fn run(code: &str) -> Value {
    let out = exec(code, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    serde_json::from_str(&out).unwrap()
}

#[test]
#[ignore]
fn channels_resolve_with_commit() {
    let v = run("return nix.channels()");
    let list = v.as_array().unwrap();
    assert_eq!(list[0]["name"], "unstable");
    assert!(list.len() >= 2, "{v}");
    for c in list {
        assert!(c["alias"].as_str().unwrap().starts_with("latest-"), "{c}");
    }
    assert_eq!(run("return nix.channel('unstable').commit.length"), 40);
}

#[test]
#[ignore]
fn stable_is_the_newest_release() {
    let v = run("return [nix.channel('stable').name, nix.channels()[1].name]");
    assert_eq!(v[0], v[1]);
}

#[test]
#[ignore]
fn unknown_channel_lists_known_ones() {
    let err = exec("return nix.channel('9.99')", &Limits::default()).unwrap_err();
    assert!(
        err.contains("unknown channel") && err.contains("unstable"),
        "{err}"
    );
}

#[test]
#[ignore]
fn package_get_exact_attr() {
    let v = run("return nix.packages.get('ripgrep')");
    assert_eq!(v["attr"], "ripgrep");
    assert_eq!(v["mainProgram"], "rg");
    assert!(!v["version"].as_str().unwrap().is_empty());
    assert_eq!(
        run("return nix.packages.get('no-such-package-xyz')"),
        Value::Null
    );
}

#[test]
#[ignore]
fn package_search_ranks_exact_name_first() {
    let v = run("return nix.packages.search('ripgrep', {limit: 5}).map(p => p.attr)");
    assert_eq!(v[0], "ripgrep");
}

#[test]
#[ignore]
fn package_search_takes_dotted_attr_paths() {
    // Which python<version>Packages sets search.nixos.org indexes rotates
    // with nixpkgs releases (recurseIntoAttrs moves), so discover a current
    // one instead of pinning a version that will leave the index.
    let v = run(
        "const name = nix.packages.search('matplotlib', {limit: 10})\
           .map(p => p.attr)\
           .find(a => /^python\\d+Packages\\.matplotlib$/.test(a));\
         return [name, nix.packages.search(name, {limit: 3})[0]?.attr]",
    );
    assert!(v[0].is_string(), "{v}");
    assert_eq!(v[0], v[1]);
    let v = run("return nix.packages.search('kdePackages.qt6ct', {limit: 3}).map(p => p.attr)");
    assert_eq!(v[0], "kdePackages.qt6ct");
}

#[test]
#[ignore]
fn package_search_is_case_insensitive() {
    let v = run("return nix.packages.search('RIPGREP', {limit: 5}).map(p => p.attr)");
    assert!(v.as_array().unwrap().iter().any(|a| a == "ripgrep"), "{v}");
}

#[test]
#[ignore]
fn package_search_finds_by_program() {
    let v = run("return nix.packages.search('rg', {limit: 10}).map(p => p.attr)");
    assert!(v.as_array().unwrap().iter().any(|a| a == "ripgrep"), "{v}");
}

#[test]
#[ignore]
fn search_limit_is_clamped() {
    assert_eq!(
        run("return nix.packages.search('python', {limit: 1000}).length"),
        100
    );
    assert_eq!(
        run("return nix.packages.search('python', {limit: 0}).length"),
        1
    );
}

#[test]
#[ignore]
fn empty_query_is_rejected() {
    let err = exec("return nix.packages.search('  ')", &Limits::default()).unwrap_err();
    assert!(err.contains("empty"), "{err}");
}

#[test]
#[ignore]
fn option_get_strips_html() {
    let v = run("return nix.options.get('services.openssh.enable')");
    assert_eq!(v["type"], "boolean");
    assert_eq!(v["default"], "false");
    let d = v["description"].as_str().unwrap();
    assert!(d.contains("OpenSSH") && !d.contains('<'), "{d}");
}

#[test]
#[ignore]
fn option_search_ranks_namespace_first() {
    let v = run("return nix.options.search('services.openssh', {limit: 5}).map(o => o.name)");
    assert!(
        v[0].as_str().unwrap().starts_with("services.openssh"),
        "{v}"
    );
}

#[test]
#[ignore]
fn versions_carry_commits() {
    let v = run("return nix.versions('python3')");
    let list = v.as_array().unwrap();
    assert!(list.len() > 5, "{v}");
    let first = &list[0];
    assert_eq!(first["commit"].as_str().unwrap().len(), 40);
    assert!(
        first["attrPaths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == "python3"),
        "{first}"
    );
    assert_eq!(
        run("return nix.versions('no-such-package-xyz')"),
        serde_json::json!([])
    );
}

#[test]
#[ignore]
fn nixos_option_names_its_module() {
    let v = run("return nix.options.get('services.openssh.enable').declaredBy");
    assert!(v.as_str().unwrap().ends_with("sshd.nix"), "{v}");
}

#[test]
#[ignore]
fn home_manager_options_are_indexed() {
    let v = run("return nix.options.get('programs.git.enable', {source: 'home-manager'})");
    assert_eq!(v["type"], "boolean");
    assert!(
        v["declaredBy"]
            .as_str()
            .unwrap()
            .starts_with("home-manager/"),
        "{v}"
    );
    let v = run(
        "return nix.options.search('programs.git', {source: 'home-manager', limit: 5}).map(o => o.name)",
    );
    assert!(
        v.as_array()
            .unwrap()
            .iter()
            .all(|n| n.as_str().unwrap().starts_with("programs.git.")),
        "{v}"
    );
}

#[test]
#[ignore]
fn darwin_options_are_indexed() {
    let v = run("return nix.options.get('system.defaults.dock.autohide', {source: 'darwin'})");
    assert!(v["type"].as_str().unwrap().contains("boolean"), "{v}");
    let v = run(
        "return nix.options.search('dock autohide', {source: 'darwin', limit: 3}).map(o => o.name)",
    );
    assert_eq!(v[0], "system.defaults.dock.autohide");
}

#[test]
#[ignore]
fn unknown_option_source_is_rejected() {
    let err = exec(
        "return nix.options.search('x', {source: 'nixvim'})",
        &Limits::default(),
    )
    .unwrap_err();
    assert!(
        err.contains("unknown option source") && err.contains("home-manager"),
        "{err}"
    );
}
