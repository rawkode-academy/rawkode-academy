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
      # The managed devices' system image (A24): API 35, x86_64.
      androidDevicePlatform = "35";

      workspaceToml = lib.importTOML ./Cargo.toml;
      cliToml = lib.importTOML ./crates/dern-cli/Cargo.toml;
      gpuiToml = lib.importTOML ./apps/desktop-gpui/Cargo.toml;

      # What the GPUI desktop client (apps/desktop-gpui) links against or loads
      # at run time on Linux, checked against the resolved gpui 0.3.0 tree.
      # The dern-gpui package and the Linux dev shell use them (design-gpui
      # section 9.2); the root workspace never links them.
      gpuiBuildLibraries =
        pkgs: with pkgs; [
          fontconfig
          freetype
          libxkbcommon
        ];
      gpuiRuntimeLibraries =
        pkgs: with pkgs; [
          libGL
          libxkbcommon
          vulkan-loader
          wayland
          libx11
          libxcb
        ];

      # The GPUI spike, built for `pkgs`' host platform. When that differs
      # from the build platform (a cross build) Nix skips the check phase, so
      # the tests run after the build under qemu-user instead.
      gpuiPackage =
        { pkgs, rustPlatform }:
        let
          inherit (pkgs.stdenv) buildPlatform hostPlatform;
          cross = !(buildPlatform.canExecute hostPlatform);
          rustTarget = hostPlatform.rust.rustcTarget;
          runnerVariable = "CARGO_TARGET_${
            lib.toUpper (builtins.replaceStrings [ "-" ] [ "_" ] rustTarget)
          }_RUNNER";
        in
        rustPlatform.buildRustPackage {
          pname = gpuiToml.package.name;
          inherit (gpuiToml.package) version;
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [ ./apps/desktop-gpui ];
          };
          cargoRoot = "apps/desktop-gpui";
          buildAndTestSubdir = "apps/desktop-gpui";
          cargoLock.lockFile = ./apps/desktop-gpui/Cargo.lock;
          nativeBuildInputs = [
            pkgs.buildPackages.pkg-config
            pkgs.buildPackages.makeWrapper
          ]
          ++ lib.optionals cross [ pkgs.buildPackages.qemu-user ];
          buildInputs = lib.unique (gpuiBuildLibraries pkgs ++ gpuiRuntimeLibraries pkgs);
          # Headless TestAppContext tests; no display needed. Debug, because
          # release builds do not record the debug selectors the tests read.
          doCheck = true;
          checkType = "debug";
          postBuild = lib.optionalString cross ''
            (
              cd apps/desktop-gpui
              export ${runnerVariable}=qemu-${hostPlatform.qemuArch}
              cargo test --locked --offline --target ${rustTarget}
            )
          '';
          # The renderer and the Wayland and X11 clients load these with dlopen.
          postFixup = ''
            wrapProgram $out/bin/dern-gpui \
              --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath (gpuiRuntimeLibraries pkgs)}
          '';

          meta = {
            description = "Dern desktop client on GPUI (build spike)";
            homepage = "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern";
            license = lib.licenses.agpl3Plus;
            mainProgram = "dern-gpui";
            platforms = lib.platforms.linux;
          };
        };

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
            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.installShellFiles
            ];
            buildInputs = [ pkgs.aws-lc ];
            DERN_FIDO_PYTHON = "${pkgs.python3.withPackages (ps: [ ps.fido2 ])}/bin/python3";
            # The CLI and the browser extension's Native Messaging host.
            cargoBuildFlags = [
              "--package"
              cliToml.package.name
              "--package"
              "dern-agent"
              "--bins"
            ];

            postInstall = lib.optionalString (pkgs.stdenv.buildPlatform.canExecute pkgs.stdenv.hostPlatform) ''
              installShellCompletion --cmd dern \
                --bash <(HOME=$TMPDIR $out/bin/dern completions bash) \
                --zsh <(HOME=$TMPDIR $out/bin/dern completions zsh) \
                --fish <(HOME=$TMPDIR $out/bin/dern completions fish)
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

          # WP-0 build spike of the GPUI desktop client: a hello-world window,
          # no Dern code yet. Its own Cargo workspace and lock file.
          dern-gpui = gpuiPackage {
            inherit pkgs rustPlatform;
          };

          # The same spike cross-built for aarch64-linux on an x86_64-linux
          # host, with its tests run under qemu-user, for hosts that have no
          # aarch64 builder. It links aarch64 libraries from nixpkgs' cross
          # package set, so it also proves the system library list there.
          dern-gpui-aarch64-linux =
            let
              crossPkgs = pkgs.pkgsCross.aarch64-multiplatform;
              crossToolchain = fenix.packages.${pkgs.stdenv.buildPlatform.system}.combine [
                fenixToolchain
                fenix.packages.${pkgs.stdenv.buildPlatform.system}.targets.aarch64-unknown-linux-gnu.stable.rust-std
              ];
            in
            gpuiPackage {
              pkgs = crossPkgs;
              rustPlatform = crossPkgs.makeRustPlatform {
                cargo = crossToolchain;
                rustc = crossToolchain;
              };
            };
          dern-browser-extension = pkgs.callPackage ./nix/browser-extension.nix { };

          # The host for the extension built above, unpacked into Chromium
          # from the store and installed into Firefox. The Home Manager module
          # builds its own, for the user's Dern home and extension IDs.
          dern-native-messaging-host = pkgs.callPackage ./nix/native-messaging-host.nix {
            inherit dern;
            chromiumExtensionIds = [
              (import ./nix/chromium-extension-id.nix lib dern-browser-extension.chromiumPath)
            ];
          };

          dern-desktop = pkgs.callPackage ./nix/desktop.nix {
            inherit rustPlatform;
            # The hook's cargo must be fenix's too, for rust-version 1.100.
            cargo-tauri = pkgs.cargo-tauri // {
              hook = pkgs.cargo-tauri.hook.override { cargo = fenixToolchain; };
            };
          };
        in
        {
          inherit
            dern
            dern-browser-extension
            dern-native-messaging-host
            dern-desktop
            ;
          default = dern;
        }
        // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux { inherit dern-gpui; }
        // lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "x86_64-linux") {
          inherit dern-gpui-aarch64-linux;
        };
    in
    {
      packages = forAllSystems packagesFor;

      # Adds this flake's packages to nixpkgs, for systems it builds for.
      overlays.default =
        final: _prev:
        lib.filterAttrs (name: _: name != "default") (
          self.packages.${final.stdenv.hostPlatform.system} or { }
        );

      # programs.dern for Home Manager: the CLI, the agent as a user service,
      # the desktop app and the browser extension's Native Messaging host.
      homeModules.default = import ./nix/home-manager.nix self;
      homeManagerModules.default = self.homeModules.default;

      checks = forAllSystems (
        pkgs:
        let
          packages = self.packages.${pkgs.stdenv.hostPlatform.system};
        in
        {
          inherit (packages) dern dern-browser-extension dern-native-messaging-host;
        }
        // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          inherit (packages) dern-gpui;
          home-manager-module = pkgs.callPackage ./nix/home-manager-check.nix {
            module = self.homeModules.default;
          };
        }
        // lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "x86_64-linux") {
          inherit (packages) dern-gpui-aarch64-linux;
        }
      );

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
          androidSdkWith =
            {
              emulator ? false,
            }:
            (pkgs.androidenv.composeAndroidPackages (
              {
                platformVersions = [ androidPlatform ];
                buildToolsVersions = [ androidBuildTools ];
                platformToolsVersion = "latest";
                includeNDK = true;
                ndkVersions = [ androidNdk ];
                cmakeVersions = [ "3.22.1" ];
                includeEmulator = false;
                includeSystemImages = false;
              }
              # The managed devices of apps/android/app (A24): the emulator and
              # the API 35 x86_64 Google APIs images, 4 KB and 16 KB pages. The
              # Nix SDK is read-only, so Gradle finds them here and downloads
              # nothing.
              // lib.optionalAttrs emulator {
                platformVersions = [
                  androidDevicePlatform
                  androidPlatform
                ];
                includeEmulator = true;
                includeSystemImages = true;
                systemImageTypes = [
                  "google_apis"
                  "google_apis_ps16k"
                ];
                abiVersions = [ "x86_64" ];
              }
            )).androidsdk;
          androidSdk = androidSdkWith { };
          androidEnvironment =
            sdk:
            let
              root = "${sdk}/libexec/android-sdk";
            in
            {
              ANDROID_HOME = root;
              ANDROID_SDK_ROOT = root;
              ANDROID_NDK_HOME = "${root}/ndk/${androidNdk}";
              # Gradle's Maven aapt2 is dynamically linked and will not run on NixOS.
              GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${root}/build-tools/${androidBuildTools}/aapt2";
            };
          isLinux = pkgs.stdenv.hostPlatform.isLinux;
          defaultShell = pkgs.mkShell (
            {
              inputsFrom = [
                node.devShells.${system}.default
                self.packages.${system}.dern
              ];
              packages = [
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
                # scripts/android-verify-bundle.sh reads the release bundle's
                # manifest, and unpacks its libraries and dex files.
                pkgs.bundletool
                pkgs.unzip
              ]
              ++ lib.optionals androidSupported [ androidSdk ]
              # The GPUI desktop client (apps/desktop-gpui): headless window
              # checks with weston --backend=headless or xvfb-run, on Mesa's
              # lavapipe (Vulkan) and llvmpipe (GLES), and its packaging tools.
              ++ lib.optionals isLinux [
                pkgs.weston
                pkgs.xvfb-run
                pkgs.mesa
                pkgs.wl-clipboard
                pkgs.desktop-file-utils
                pkgs.appstream
              ];
              buildInputs = lib.optionals isLinux (
                lib.unique (gpuiBuildLibraries pkgs ++ gpuiRuntimeLibraries pkgs)
              );
              JAVA_HOME = "${pkgs.jdk17}";
            }
            // lib.optionalAttrs isLinux {
              LD_LIBRARY_PATH = lib.makeLibraryPath (gpuiRuntimeLibraries pkgs);
              # scripts/desktop-window-smoke.sh takes lavapipe and llvmpipe from
              # here, not from the host's drivers.
              GPUI_SMOKE_MESA = "${pkgs.mesa}";
            }
            // lib.optionalAttrs androidSupported (androidEnvironment androidSdk)
          );
        in
        {
          default = defaultShell;
        }
        # The managed-device shell (A24): the default shell's Rust and JDK with
        # an Android SDK that adds the emulator and the system images. Kept
        # apart so the default shell stays small. Only x86_64 Linux runs the
        # x86_64 images under KVM, which the nightly androidDevices job needs.
        // lib.optionalAttrs (system == "x86_64-linux") {
          android-emulator =
            let
              emulatorSdk = androidSdkWith { emulator = true; };
            in
            pkgs.mkShell (
              {
                packages = [
                  rustToolchain
                  pkgs.jdk17
                  pkgs.cargo-ndk
                  pkgs.nodejs_24
                  # Gradle marks the managed devices' AVD folders no-copy-on-write.
                  pkgs.e2fsprogs
                  emulatorSdk
                ];
                JAVA_HOME = "${pkgs.jdk17}";
              }
              // androidEnvironment emulatorSdk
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
