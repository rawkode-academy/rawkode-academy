{
  description = "Tartan: the tt command-line tool, and the development shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # The command-line tool: `nix profile install "<this repository>?dir=projects/tartan#tt"`.
      packages = forAll (pkgs: rec {
        default = tt;
        tt = pkgs.rustPlatform.buildRustPackage {
          pname = "tt";
          version = (nixpkgs.lib.importTOML ./Cargo.toml).workspace.package.version;
          src = nixpkgs.lib.fileset.toSource {
            root = ./.;
            fileset = nixpkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ./lexicons ];
          };
          cargoLock = {
            lockFile = ./Cargo.lock;
            allowBuiltinFetchGit = true;
          };
          # The workspace asks for a newer Rust than the pinned nixpkgs has; `tt` builds with both.
          cargoBuildFlags = [ "-p" "tt" "--ignore-rust-version" ];
          # Its tests sign in to a running forge; Tartan's CI runs them.
          doCheck = false;
          meta = {
            description = "Tartan's command-line tool: sign-in, plain Git with it, access tokens and signing";
            license = nixpkgs.lib.licenses.agpl3Plus;
            mainProgram = "tt";
          };
        };
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            # rustup installs the toolchain pinned in rust-toolchain.toml on first use.
            rustup
            git
            nodejs
            openspec
            cue
            rclone
            rustfs
            jq
            curl
            wasm-tools
            # The CUE evaluator's bridge is built with Go.
            go
            # Builds walgit (WALGIT_BIN), which needs protoc.
            protobuf
            # The CNCF distribution `registry` binary (REGISTRY_BIN).
            distribution
          ] ++ lib.optionals stdenv.isLinux [
            # The slim pilot image has no system fonts. Chromium needs a fallback
            # even while the web fonts are loading, before the first page can render.
            (writeShellScriptBin "chromium" ''
              export FONTCONFIG_FILE=${makeFontsConf {
                fontDirectories = [ dejavu_fonts liberation_ttf ];
                impureFontDirectories = [];
                includes = [];
              }}
              exec ${chromium}/bin/chromium "$@"
            '')
          ];

          shellHook = ''
            export REGISTRY_BIN="$(command -v registry)"
            export CUE_BIN="$(command -v cue)"
          '';
        };
      });
    };
}
