{
  description = "Sough: a local-first RSS and podcast listener on atproto spaces";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Stable Rust with the Android std targets that `cargo ndk` cross-compiles to.
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Node 24 runs the local atproto devnet.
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
      forAllSystems =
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

      # Keep in step with apps/flutter/android/app/build.gradle.kts and the CI SDK step in env.cue.
      androidPlatform = "36";
      androidBuildTools = "36.0.0";
      androidNdk = "28.2.13676358";
    in
    {
      devShells = forAllSystems (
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
              inputsFrom = [ node.devShells.${system}.default ];
              packages =
                [
                  rustToolchain
                  pkgs.cargo-deny
                  pkgs.cargo-ndk
                  pkgs.pkg-config
                  pkgs.jq
                  pkgs.flutter
                  pkgs.jdk17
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
