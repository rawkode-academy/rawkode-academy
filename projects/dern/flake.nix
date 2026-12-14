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

      # Keep in step with apps/android/gradle/libs.versions.toml and
      # apps/flutter/android/app/build.gradle.kts.
      androidPlatform = "36";
      androidBuildTools = "36.0.0";
      androidNdk = "28.2.13676358";

      workspaceToml = lib.importTOML ./Cargo.toml;
      cliToml = lib.importTOML ./crates/dern-cli/Cargo.toml;

      packagesFor =
        pkgs:
        let
          # rscue needs Rust 1.100, newer than nixpkgs' rustc, so the
          # package builds with the same fenix stable toolchain as the shell.
          fenixToolchain = fenix.packages.${pkgs.stdenv.hostPlatform.system}.stable.minimalToolchain;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = fenixToolchain;
            rustc = fenixToolchain;
          };

          dern = rustPlatform.buildRustPackage {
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
            cargoLock = {
              lockFile = ./Cargo.lock;
              # rscue is a git dependency pinned by rev in Cargo.toml. When
              # that rev changes, set this to lib.fakeHash, run
              # `nix build .#dern` and copy the hash Nix reports.
              outputHashes."rscue-core-0.18.0" = "sha256-vuNfFcEg+HW86OqET8ipkOrJndfbLWi8KmcsggrYlNM=";
            };
            # rscue's loader links ureq with rustls' aws-lc-rs provider (never
            # used: dern-cue keeps rscue offline). nixpkgs' cargo hook makes
            # aws-lc-sys link a system AWS-LC, found through pkg-config.
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.aws-lc ];
            DERN_FIDO_PYTHON = "${pkgs.python3.withPackages (ps: [ ps.fido2 ])}/bin/python3";
            cargoBuildFlags = [
              "--package"
              cliToml.package.name
            ];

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
        # The Tauri shell (apps/desktop/src-tauri with the tauri-desktop
        # feature) links WebKitGTK, which the default shell leaves out. CI's
        # desktopTauriShell task lints and tests it here.
        // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          tauri = pkgs.mkShell {
            packages = [
              rustToolchain
              pkgs.pkg-config
              pkgs.webkitgtk_4_1
              pkgs.gtk3
              pkgs.libsoup_3
              pkgs.openssl
              pkgs.glib
            ];
          };
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
