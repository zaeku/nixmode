{
  description = "Code Mode for Nix: query nixpkgs, NixOS, Home Manager and nix-darwin options from a JavaScript program";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "nixmode";
          version = (pkgs.lib.importTOML ./Cargo.toml).package.version;
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./src
              ./tests
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          # nixpkgs' Rust hooks link system libraries instead of the copies the
          # crates bundle: aws-lc for rustls (through ureq), and sqlite.
          nativeBuildInputs = [ pkgs.pkg-config ];
          buildInputs = [
            pkgs.aws-lc
            pkgs.sqlite
          ];
          # Runs the offline tests; the live ones are #[ignore] and need network.
          doCheck = true;
          meta = {
            description = "Code Mode for Nix";
            mainProgram = "nixmode";
            license = with pkgs.lib.licenses; [ mit asl20 ];
          };
        };
      });

      checks = forAllSystems (pkgs: {
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            cargo-mutants
            clippy
            rustfmt
            rust-analyzer
            sqlite
          ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
