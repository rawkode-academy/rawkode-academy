# The Tauri v2 desktop app (apps/desktop): the React UI built by Vite and the
# `dern-desktop` shell with the tauri-desktop feature. On Linux the output is
# the Debian bundle's /usr tree (bin/dern-desktop, a .desktop entry and
# icons); on macOS it is Applications/Dern.app.
{
  lib,
  stdenv,
  rustPlatform,
  cargo-tauri,
  fetchNpmDeps,
  npmHooks,
  nodejs_24,
  pkg-config,
  wrapGAppsHook3,
  webkitgtk_4_1,
  gtk3,
  libsoup_3,
  openssl,
  glib-networking,
  aws-lc,
}:
let
  root = ../.;
  tauriToml = lib.importTOML (root + "/apps/desktop/src-tauri/Cargo.toml");
  # The UI's npm tree, without anything a local build left behind.
  uiFiles = lib.fileset.difference (root + "/apps/desktop") (
    lib.fileset.unions [
      (lib.fileset.maybeMissing (root + "/apps/desktop/node_modules"))
      (lib.fileset.maybeMissing (root + "/apps/desktop/dist"))
      (lib.fileset.maybeMissing (root + "/apps/desktop/src-tauri/target"))
    ]
  );
in
rustPlatform.buildRustPackage (finalAttrs: {
  pname = tauriToml.package.name;
  inherit (tauriToml.package) version;

  # src-tauri depends on crates/dern-desktop-core, whose manifest inherits from
  # the root workspace, so the root Cargo.toml and the crates come too.
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/crates")
      uiFiles
    ];
  };

  cargoRoot = "apps/desktop/src-tauri";
  buildAndTestSubdir = "apps/desktop/src-tauri";
  cargoLock = {
    lockFile = root + "/apps/desktop/src-tauri/Cargo.lock";
    # Keep in step with the dern package in flake.nix.
    outputHashes."rscue-core-0.18.0" = "sha256-vuNfFcEg+HW86OqET8ipkOrJndfbLWi8KmcsggrYlNM=";
  };
  buildFeatures = [ "tauri-desktop" ];

  npmRoot = "apps/desktop";
  npmDeps = fetchNpmDeps {
    name = "${finalAttrs.pname}-${finalAttrs.version}-npm-deps";
    src = lib.fileset.toSource {
      root = root + "/apps/desktop";
      fileset = lib.fileset.unions [
        (root + "/apps/desktop/package.json")
        (root + "/apps/desktop/package-lock.json")
      ];
    };
    # When apps/desktop/package-lock.json changes, set this to lib.fakeHash,
    # run `nix build .#dern-desktop` and copy the hash Nix reports.
    hash = "sha256-vnv36xAlKOXPWDNwMPouGkfZsOxBl3ZF3sKHfSfdjCQ=";
  };

  nativeBuildInputs = [
    cargo-tauri.hook
    npmHooks.npmConfigHook
    nodejs_24
    pkg-config
  ]
  ++ lib.optionals stdenv.hostPlatform.isLinux [ wrapGAppsHook3 ];

  # rscue's loader links ureq with rustls' aws-lc-rs provider, as in the dern
  # package; nixpkgs' cargo hook links aws-lc-sys to a system AWS-LC.
  buildInputs = [
    aws-lc
  ]
  ++ lib.optionals stdenv.hostPlatform.isLinux [
    webkitgtk_4_1
    gtk3
    libsoup_3
    openssl
    glib-networking
  ];

  # CI runs src-tauri's tests (and the UI's vitest suite) on its own; this
  # build proves the shell compiles, links and bundles.
  doCheck = false;

  meta = {
    description = "Dern desktop app (Tauri)";
    homepage = "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern/apps/desktop";
    license = lib.licenses.agpl3Plus;
    mainProgram = "dern-desktop";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
})
