# nixmode

Code Mode for Nix. `nixmode` lets an agent query the current state of nixpkgs
by writing a short JavaScript program instead of calling one tool per lookup.
The program runs in an embedded QuickJS sandbox whose only bindings are the
`nix` API, and its return value is printed as JSON.

It answers from public search data:

- packages and their metadata in each channel, from search.nixos.org
- NixOS options, from search.nixos.org
- Home Manager and nix-darwin options, from their published manuals
- the version history of a package and the nixpkgs commit that shipped each
  version, from NixHub

It reads that data over HTTPS only. It never evaluates, builds or fetches Nix
code, so it does not need Nix installed.

## Usage

```sh
nixmode types        # print the TypeScript declarations of the `nix` API
nixmode exec <<'JS'  # run the program on stdin, print its return value as JSON
const p = nix.packages.get("ripgrep");
return { version: p.version, program: p.mainProgram };
JS
```

Quote the heredoc delimiter (`<<'JS'`) so the shell leaves `$` and backticks in
the program alone. One program can chain several lookups and filter the
results, so it returns only what the caller needs.

`nixmode --help` prints a short guide and `nixmode --version` the version.

## Install

With Nix:

```sh
nix run github:zaeku/nixmode -- types   # try it without installing
nix profile install github:zaeku/nixmode
```

With Cargo:

```sh
cargo binstall nixmode   # prebuilt binary, needs cargo-binstall
cargo install nixmode    # build from source
```

Each [release](https://github.com/zaeku/nixmode/releases) from 0.1.2 on has
binaries for macOS and Linux, on ARM and x86_64.

## Agent skill

`skill/nixmode/SKILL.md` is an agent skill that tells an agent when to use
`nixmode` and how. For Claude Code, put it in a skills folder:

```sh
mkdir -p ~/.claude/skills/nixmode
curl -fsSL -o ~/.claude/skills/nixmode/SKILL.md \
  https://raw.githubusercontent.com/zaeku/nixmode/main/skill/nixmode/SKILL.md
```

## Cache

Responses are cached for one hour in a SQLite database, `cache.db`, in the
first of these directories that is set:

1. `$NIXMODE_CACHE_DIR`
2. `$XDG_CACHE_HOME/nixmode`
3. `~/.cache/nixmode`

When a request fails, for example while offline, `nixmode` answers with the
cached response if it is at most seven days old, and says so on stderr.

## Search credentials

search.nixos.org requires the public credentials that its own web frontend
uses, and `nixmode` sends them by default. If a search fails with
`401 Unauthorized`, the frontend's credentials have changed. Set the new ones
as `user:password`:

```sh
export NIXMODE_SEARCH_AUTH='user:password'
```

## Development

```sh
nix develop                       # toolchain and cargo-mutants
cargo test                        # offline tests
cargo test -- --include-ignored   # also the tests against the live services
```

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
