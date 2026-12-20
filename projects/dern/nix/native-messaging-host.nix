# The browser extension's Native Messaging host: `dern-nmh` and the host
# manifests that tell browsers where it lives.
#
#   libexec/dern-nmh                                              the host
#   lib/mozilla/native-messaging-hosts/academy.rawkode.dern.json  Firefox
#   etc/chromium/native-messaging-hosts/academy.rawkode.dern.json Chromium family
#
# The two manifest directories are the layouts nixpkgs' wrapFirefox and Home
# Manager's programs.<browser>.nativeMessagingHosts read.
#
# The browser starts the host with its own environment, so the wrapper sets
# what the host needs to agree with the agent: the extra extension origins
# (dern-nmh and dern-agent both check the caller against them) and, when
# given, the Dern home whose agent socket to use.
{
  lib,
  stdenvNoCC,
  makeWrapper,
  dern,
  # 32-letter Chromium extension IDs allowed to reach dern-agent.
  chromiumExtensionIds ? [ ],
  # Firefox add-on IDs. dern-nmh always allows the official one.
  firefoxExtensionIds ? [ "dern@rawkode.academy" ],
  # The Dern home directory (DERN_HOME). The agent socket is <home>/agent.sock.
  dernHome ? null,
}:
let
  hostName = "academy.rawkode.dern";
  description = "Dern Native Messaging host (end-to-end encrypted bridge to dern-agent)";
  host = "${placeholder "out"}/libexec/dern-nmh";

  chromiumOrigins = map (id: "chrome-extension://${id}/") chromiumExtensionIds;
  allowedOrigins = lib.unique (chromiumOrigins ++ firefoxExtensionIds);

  firefoxManifest = builtins.toJSON {
    name = hostName;
    inherit description;
    path = host;
    type = "stdio";
    allowed_extensions = firefoxExtensionIds;
  };
  chromiumManifest = builtins.toJSON {
    name = hostName;
    inherit description;
    path = host;
    type = "stdio";
    allowed_origins = chromiumOrigins;
  };
in
assert lib.all (id: builtins.match "[a-p]{32}" id != null) chromiumExtensionIds;
stdenvNoCC.mkDerivation {
  pname = "dern-native-messaging-host";
  inherit (dern) version;

  dontUnpack = true;
  nativeBuildInputs = [ makeWrapper ];

  passAsFile = [
    "firefoxManifest"
    "chromiumManifest"
  ];
  inherit firefoxManifest chromiumManifest;

  installPhase = ''
    runHook preInstall

    makeWrapper ${lib.getExe' dern "dern-nmh"} $out/libexec/dern-nmh ${
      lib.escapeShellArgs (
        [
          "--set"
          "DERN_NMH_ALLOWED_ORIGINS"
          (lib.concatStringsSep "," allowedOrigins)
        ]
        ++ lib.optionals (dernHome != null) [
          "--set"
          "DERN_HOME"
          dernHome
        ]
      )
    }

    install -Dm644 $firefoxManifestPath $out/lib/mozilla/native-messaging-hosts/${hostName}.json
    install -Dm644 $chromiumManifestPath $out/etc/chromium/native-messaging-hosts/${hostName}.json

    runHook postInstall
  '';

  passthru = {
    inherit hostName allowedOrigins;
  };

  meta = {
    inherit description;
    homepage = "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern";
    license = lib.licenses.agpl3Plus;
    platforms = lib.platforms.unix;
  };
}
