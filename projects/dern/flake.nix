{
  description = "Dern: a post-quantum, end-to-end encrypted secrets manager on atproto spaces";

  # The toolchains are the repository's shared flakes. They follow this flake's
  # nixpkgs, so flake.lock here pins every tool in the shell and the package.
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust = {
      url = "path:../../flakes/rust";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Node 24 runs the devnet and Quint.
    node = {
      url = "path:../../flakes/node";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust,
      node,
    }:
    let
      inherit (nixpkgs) lib;

      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      workspaceToml = lib.importTOML ./Cargo.toml;
      cliToml = lib.importTOML ./crates/dern-cli/Cargo.toml;

      # dern-cue-bridge's build script compiles CUE's Go evaluator with `go build`,
      # which needs the network. Nix builds are sandboxed, so the Go bridge is
      # built here as its own derivation and handed to the build script
      # through CUE_BRIDGE_PATH. go.mod/go.sum stay pinned to cuelang.org/go;
      # any Go dependency bump only needs `cueBridgeVendorHash` updating: set it
      # to lib.fakeHash, run `nix build .#cue-bridge` and copy the hash Nix
      # reports.
      cueBridgeVendorHash = "sha256-UD/YJvkzTVVI2gx8LsY8DSKaNIYcDsx+RrtzgryUec8=";

      packagesFor =
        pkgs:
        let
          cueBridge = pkgs.buildGoModule {
            pname = "cue-bridge";
            inherit (workspaceToml.workspace.package) version;
            src = lib.fileset.toSource {
              root = ./crates/dern-cue-bridge;
              fileset = lib.fileset.unions [
                ./crates/dern-cue-bridge/go.mod
                ./crates/dern-cue-bridge/go.sum
                ./crates/dern-cue-bridge/bridge.go
                ./crates/dern-cue-bridge/bridge_test.go
              ];
            };
            vendorHash = cueBridgeVendorHash;
            env.CGO_ENABLED = "1";
            buildPhase = ''
              runHook preBuild
              go build -buildmode=c-archive -o libcue_bridge.a bridge.go
              runHook postBuild
            '';
            doCheck = false;
            installPhase = ''
              runHook preInstall
              install -Dm644 -t $out/release libcue_bridge.a libcue_bridge.h
              runHook postInstall
            '';
          };

          dern = pkgs.rustPlatform.buildRustPackage {
            pname = cliToml.package.name;
            inherit (workspaceToml.workspace.package) version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./crates
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [
              "--package"
              cliToml.package.name
            ];

            # The build script skips a prebuilt bridge that looks older than
            # its Go sources, and store paths all carry the epoch as their
            # mtime, so hand it a freshly touched copy.
            preBuild = ''
              export CUE_BRIDGE_PATH=$TMPDIR/cue-bridge
              install -Dm644 -t $CUE_BRIDGE_PATH/release ${cueBridge}/release/*
              touch $CUE_BRIDGE_PATH/release/*
            '';

            # CI runs the full suite with `cargo test --workspace`; the package
            # build only proves the binary compiles and links.
            doCheck = false;

            meta = {
              description = "Post-quantum, end-to-end encrypted secrets manager on atproto spaces";
              homepage = "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern";
              license = lib.licenses.agpl3Plus;
              mainProgram = "dern";
            };
          };
        in
        {
          inherit dern;
          cue-bridge = cueBridge;
          default = dern;
        };
    in
    {
      packages = forAllSystems packagesFor;

      checks = forAllSystems (pkgs: {
        inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) dern;
      });

      devShells = forAllSystems (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [
              rust.devShells.${system}.default
              node.devShells.${system}.default
              self.packages.${system}.dern
            ];
            packages = with pkgs; [
              # dern-cue-bridge compiles CUE's Go evaluator.
              go
              cargo-deny
              # Fuzzing runs on the stable toolchain; see scripts/fuzz.sh.
              cargo-fuzz
              # scripts/e2e.sh reads devnet.json.
              jq
            ];
          };
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
