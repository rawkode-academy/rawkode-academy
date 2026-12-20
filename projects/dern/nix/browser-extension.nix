# The Manifest V3 browser extension (apps/extension), built for Chromium-based
# browsers and for Firefox.
#
#   share/dern/browser-extension/chrome   unpacked Chromium bundle (Load unpacked
#                                         or --load-extension)
#   share/dern/browser-extension/firefox  unpacked Firefox bundle
#   share/dern/browser-extension/dern.xpi the Firefox bundle as an unsigned XPI
#   share/mozilla/extensions/{ec8030f7-c20a-464f-9b0e-13a3a9e97384}/dern@rawkode.academy.xpi
#                                         the layout Home Manager's
#                                         programs.firefox.profiles.<name>.extensions.packages
#                                         installs from
{
  lib,
  buildNpmPackage,
  nodejs_24,
  zip,
}:
let
  addonId = "dern@rawkode.academy";
  # Firefox's application ID, under which it looks for global extensions.
  firefoxAppId = "{ec8030f7-c20a-464f-9b0e-13a3a9e97384}";
  root = ../apps/extension;
  manifest = lib.importJSON (root + "/manifest.json");
  # The Chromium ID pinned by the manifest key in scripts/build.mjs, whose
  # tests check that the key gives this ID.
  chromiumExtensionId =
    let
      line =
        lib.findFirst (lib.hasPrefix "export const CHROMIUM_EXTENSION_ID = ")
          (throw "no CHROMIUM_EXTENSION_ID in build.mjs")
          (lib.splitString "\n" (builtins.readFile (root + "/scripts/build.mjs")));
    in
    builtins.head (builtins.match ''export const CHROMIUM_EXTENSION_ID = "([a-p]{32})";'' line);
in
buildNpmPackage (finalAttrs: {
  pname = "dern-browser-extension";
  inherit (manifest) version;

  # The tests check the extension's X-Wing against dern-core's known answers
  # and its pinned Chromium ID against dern-nmh's default allowlist.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      (lib.fileset.difference root (
        lib.fileset.unions [
          (lib.fileset.maybeMissing (root + "/node_modules"))
          (lib.fileset.maybeMissing (root + "/dist"))
        ]
      ))
      ../crates/dern-core/tests/kat/x-wing-draft-06.json
      ../crates/dern-agent/src/nmh.rs
    ];
  };
  sourceRoot = "source/apps/extension";

  nodejs = nodejs_24;
  # When apps/extension/package-lock.json changes, set this to lib.fakeHash,
  # run `nix build .#dern-browser-extension` and copy the hash Nix reports.
  npmDepsHash = "sha256-WmMhSFsk5tQ2jeBUxqvJhBQWyYPAmeKeor8DferNXiw=";

  nativeBuildInputs = [ zip ];

  # Typecheck and the vitest suite, as `npm run check` does in CI.
  doCheck = true;
  checkPhase = ''
    runHook preCheck
    npm run typecheck
    npm test
    runHook postCheck
  '';

  installPhase = ''
    runHook preInstall

    share=$out/share/dern/browser-extension
    mkdir -p $share
    cp -r dist/chrome dist/firefox $share/

    # A reproducible XPI: fixed timestamps, sorted entries, no extra fields.
    find dist/firefox -exec touch -h -d @315532800 {} +
    (cd dist/firefox && find . -type f | LC_ALL=C sort | zip -X -D -q $share/dern.xpi -@)

    mkdir -p "$out/share/mozilla/extensions/${firefoxAppId}"
    cp $share/dern.xpi "$out/share/mozilla/extensions/${firefoxAppId}/${addonId}.xpi"

    runHook postInstall
  '';

  passthru = {
    # Read by Home Manager's Firefox module.
    inherit addonId chromiumExtensionId;
    chromiumPath = "${finalAttrs.finalPackage}/share/dern/browser-extension/chrome";
  };

  meta = {
    description = "Dern browser extension for Chromium-based browsers and Firefox";
    homepage = "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern/apps/extension";
    license = lib.licenses.agpl3Plus;
    platforms = lib.platforms.all;
  };
})
