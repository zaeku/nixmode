# nixmode

Code Mode for Nix: a local command-line tool that lets an agent query the
current state of nixpkgs by writing a small JavaScript program instead of
calling one tool per lookup.

## Goal

Give agents fast, current answers about the Nix ecosystem that a local Nix
installation cannot give on its own:

- packages and their metadata in each channel (search.nixos.org)
- the version history of a package and the nixpkgs commit that shipped each
  version (NixHub)
- NixOS, Home Manager and nix-darwin options
- NixOS wiki and nix.dev documentation

One program can chain several lookups and filter the results, so the agent
gets back only the few lines it needs, in one call.

## Interface

```sh
nixmode types              # print the TypeScript declarations of the API
nixmode exec <<'JS'        # run a program, print its return value as JSON
const v = await nix.versions("python3");
return v.filter(x => x.version.startsWith("3.11")).map(x => [x.version, x.commit]);
JS
```

`types` replaces a search tool: the agent reads the declarations, or filters
them with `rg`.

## Design

- The program runs in an embedded QuickJS engine with no I/O of its own. It
  sees only the `nix.*` functions the host injects.
- The host process makes every network request, caches responses on disk,
  and limits the program's memory and run time.
- A single binary, packaged as a Nix flake.

## Scope

Lookups that need state on the local machine (reading `flake.lock`,
evaluating expressions, inspecting the Nix store) stay with the existing
`nix` CLI and are out of scope.
