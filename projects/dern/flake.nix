{
  description = "Dern: a post-quantum, end-to-end encrypted secrets manager on atproto spaces";

  # The toolchains are the repository's shared flakes. They follow this flake's
  # nixpkgs, so flake.lock here pins every tool in the shell and the package.
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Stable Rust with the Android std targets that `cargo ndk` cross-compiles to.
    fenix = {
      url = "github:nix-community/fenix";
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
      fenix,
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
      # The Android SDK is unfree and needs its licence accepted.
      forAllSystemsWithAndroid =
        f:
        lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              config = {
                allowUnfree = true;
                android_sdk.accept_license = true;
              };
            }
          )
        );

      # Keep in step with apps/flutter/android/app/build.gradle.kts.
      androidPlatform = "36";
      androidBuildTools = "36.0.0";
      androidNdk = "28.2.13676358";

      workspaceToml = lib.importTOML ./Cargo.toml;
      cliToml = lib.importTOML ./crates/dern-cli/Cargo.toml;

      # dern-cue-bridge's build script compiles CUE's Go evaluator with `go build`,
      # which needs the network. Nix builds are sandboxed, so the Go bridge is
      # built here as its own derivation and handed to the build script
      # through CUE_BRIDGE_PATH. go.mod/go.sum stay pinned to cuelang.org/go;
      # any Go dependency bump only needs `cueBridgeVendorHash` updating: set it
      # to lib.fakeHash, run `nix build .#cue-bridge` and copy the hash Nix
      # reports.
      cueBridgeVendorHash = "sha256-b/4EOmN24w2w8OZd/xk/VcscvbF//Y0nBniR2JHBrH4=";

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
            DERN_FIDO_PYTHON = "${pkgs.python3.withPackages (ps: [ ps.fido2 ])}/bin/python3";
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

      devShells = forAllSystemsWithAndroid (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
          fenixPkgs = fenix.packages.${system};

          rustToolchain = fenixPkgs.combine [
            fenixPkgs.stable.defaultToolchain
            fenixPkgs.stable.rust-src
            fenixPkgs.stable.rust-analyzer
            fenixPkgs.targets.aarch64-linux-android.stable.rust-std
            fenixPkgs.targets.armv7-linux-androideabi.stable.rust-std
            fenixPkgs.targets.x86_64-linux-android.stable.rust-std
          ];

          # The Android NDK is not published for aarch64-linux hosts.
          androidSupported = system != "aarch64-linux";
          androidSdk =
            (pkgs.androidenv.composeAndroidPackages {
              platformVersions = [ androidPlatform ];
              buildToolsVersions = [ androidBuildTools ];
              platformToolsVersion = "latest";
              includeNDK = true;
              ndkVersions = [ androidNdk ];
              cmakeVersions = [ "3.22.1" ];
              includeEmulator = false;
              includeSystemImages = false;
            }).androidsdk;
          sdkRoot = "${androidSdk}/libexec/android-sdk";
        in
        {
          default = pkgs.mkShell (
            {
              inputsFrom = [
                node.devShells.${system}.default
                self.packages.${system}.dern
              ];
              packages =
                [
                  rustToolchain
                  pkgs.pkg-config
                  # dern-cue-bridge compiles CUE's Go evaluator.
                  pkgs.go
                  pkgs.cargo-deny
                  # Fuzzing runs on the stable toolchain; see scripts/fuzz.sh.
                  pkgs.cargo-fuzz
                  # scripts/e2e.sh reads devnet.json.
                  pkgs.jq
                  # apps/flutter, and its Android build.
                  pkgs.flutter
                  pkgs.jdk17
                  pkgs.cargo-ndk
                ]
                ++ lib.optionals androidSupported [ androidSdk ];
              JAVA_HOME = "${pkgs.jdk17}";
            }
            // lib.optionalAttrs androidSupported {
              ANDROID_HOME = sdkRoot;
              ANDROID_SDK_ROOT = sdkRoot;
              ANDROID_NDK_HOME = "${sdkRoot}/ndk/${androidNdk}";
              # Gradle's Maven aapt2 is dynamically linked and will not run on NixOS.
              GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdkRoot}/build-tools/${androidBuildTools}/aapt2";
            }
          );
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
