---
name: nixmode
description: Look up current nixpkgs data with `nixmode`: packages, versions, and options for NixOS, Home Manager and nix-darwin. Use it before you answer a question about, or write configuration that names, a Nix package, option or channel, even a name you think you know. It reads public search data only and never evaluates, builds or fetches Nix code. It runs a short JavaScript program against that data: `nixmode types` prints the TypeScript declarations of the `nix` object, which is the whole API, and `nixmode exec` runs the program from stdin and prints its return value as JSON. Pass the program through a quoted heredoc.
---

# nixmode

`nixmode` runs a short JavaScript program against current nixpkgs data and prints the program's return value as JSON.

## Steps

1. Run `nixmode types`. It prints the TypeScript declarations of the `nix` object, which is the whole API.
2. Write a program that calls `nix.*` and returns only the fields you need.
3. Pass the program on stdin through a quoted heredoc:

```sh
nixmode exec <<'JS'
const p = nix.packages.get("ripgrep");
return { version: p.version, program: p.mainProgram };
JS
```

## Rules

- Quote the heredoc delimiter (`<<'JS'`). An unquoted delimiter lets the shell expand `$` and backticks inside the program.
- Combine several lookups in one program. Each `nixmode exec` call is one process, and one program can filter and join results before it returns.
- Return a small value. The whole return value is printed, so a large one fills your context.
- Read the error when a call fails. An unknown name such as `nix.search` fails with the list of names that exist.
- Pass `{ source: "home-manager" }` or `{ source: "darwin" }` to `nix.options.search` and `nix.options.get` for those option sets. The default source is NixOS.

## Scope

`nixmode` reads public search data only: search.nixos.org, NixHub, and the Home Manager and nix-darwin manuals. For the state of the local machine, such as `flake.lock`, the Nix store or an evaluation, use the `nix` command.
