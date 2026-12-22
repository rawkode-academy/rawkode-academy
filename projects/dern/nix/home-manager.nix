# Home Manager module: programs.dern.
#
# Installs the CLI, runs dern-agent as a user service, and wires up the
# desktop app and the browser extension with its Native Messaging host.
# `flake` is this flake, so the defaults come from its packages.
flake:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib)
    literalExpression
    mkEnableOption
    mkIf
    mkMerge
    mkOption
    types
    ;

  cfg = config.programs.dern;
  inherit (pkgs.stdenv.hostPlatform) isDarwin isLinux system;
  flakePackages = flake.packages.${system} or { };

  dernHome = if cfg.home != null then cfg.home else "${config.home.homeDirectory}/.dern";

  ext = cfg.browserExtension;
  chromiumExtensionIds = lib.unique (
    [ ext.package.chromiumExtensionId ] ++ ext.chromium.extraExtensionIds
  );

  nativeMessagingHost = pkgs.callPackage ./native-messaging-host.nix {
    dern = cfg.package;
    inherit chromiumExtensionIds dernHome;
    firefoxExtensionIds = lib.unique ([ ext.package.addonId ] ++ ext.firefox.extraExtensionIds);
  };
  hostFile = "${nativeMessagingHost.hostName}.json";

  # Where each browser looks for per-user Native Messaging host manifests.
  hostDirectories =
    let
      support = "Library/Application Support";
    in
    {
      firefox = {
        dir =
          if isDarwin then "${support}/Mozilla/NativeMessagingHosts" else ".mozilla/native-messaging-hosts";
        source = "lib/mozilla/native-messaging-hosts";
      };
      librewolf = {
        dir =
          if isDarwin then
            "${support}/LibreWolf/NativeMessagingHosts"
          else
            ".librewolf/native-messaging-hosts";
        source = "lib/mozilla/native-messaging-hosts";
      };
      chromium = {
        dir =
          if isDarwin then
            "${support}/Chromium/NativeMessagingHosts"
          else
            ".config/chromium/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
      google-chrome = {
        dir =
          if isDarwin then
            "${support}/Google/Chrome/NativeMessagingHosts"
          else
            ".config/google-chrome/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
      brave = {
        dir =
          if isDarwin then
            "${support}/BraveSoftware/Brave-Browser/NativeMessagingHosts"
          else
            ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
      vivaldi-snapshot = {
        dir =
          if isDarwin then
            "${support}/Vivaldi Snapshot/NativeMessagingHosts"
          else
            ".config/vivaldi-snapshot/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
      vivaldi = {
        dir =
          if isDarwin then
            "${support}/Vivaldi/NativeMessagingHosts"
          else
            ".config/vivaldi/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
      microsoft-edge = {
        dir =
          if isDarwin then
            "${support}/Microsoft Edge/NativeMessagingHosts"
          else
            ".config/microsoft-edge/NativeMessagingHosts";
        source = "etc/chromium/native-messaging-hosts";
      };
    };

  # Both the agent and dern-nmh check the calling extension against this list.
  agentEnvironment = {
    DERN_HOME = dernHome;
  }
  // lib.optionalAttrs ext.enable {
    DERN_NMH_ALLOWED_ORIGINS = lib.concatStringsSep "," nativeMessagingHost.allowedOrigins;
  };

  # The agent copies secrets for the browser extension, with these tools. They
  # go after the user's own PATH, which a systemd unit cannot extend itself.
  agentLauncher = pkgs.writeShellScript "dern-agent" ''
    export PATH="''${PATH:+$PATH:}${
      lib.makeBinPath [
        pkgs.wl-clipboard
        pkgs.xclip
      ]
    }"
    exec ${lib.getExe cfg.package} "$@"
  '';

  sshSocket = "${dernHome}/ssh-agent.sock";

  agentArgs = [
    "agent"
    "start"
    "--foreground"
  ]
  ++ lib.optionals (cfg.agent.idleTtl != null) [
    "--idle-ttl"
    cfg.agent.idleTtl
  ]
  ++ (
    if cfg.agent.sshAgent.enable then
      [
        "--ssh-sock"
        sshSocket
      ]
    else
      [ "--no-ssh" ]
  )
  ++ cfg.agent.extraArgs;
in
{
  options.programs.dern = {
    enable = mkEnableOption "Dern, the post-quantum end-to-end encrypted secrets manager";

    package = mkOption {
      type = types.package;
      default = flakePackages.dern;
      defaultText = literalExpression "dern.packages.\${system}.dern";
      description = "The Dern package, which provides `dern` and `dern-nmh`.";
    };

    home = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = literalExpression ''"''${config.xdg.dataHome}/dern"'';
      description = ''
        Dern's state directory (`DERN_HOME`). When null, Dern uses `~/.dern`.
        The agent's socket is `<home>/agent.sock`.
      '';
    };

    agent = {
      enable = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Whether to run `dern-agent`, the local unlock daemon, as a user service
          (systemd on Linux, launchd on macOS), with this module's `DERN_HOME`
          and allowed extension IDs. An agent that `dern unlock` starts on
          demand drops every `DERN_*` variable, so it allows only the official
          Firefox and Chromium builds.
        '';
      };

      idleTtl = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "15m";
        description = "Idle auto-lock timeout, passed as `--idle-ttl`.";
      };

      sshAgent.enable = mkEnableOption ''
        Dern's OpenSSH agent. The agent listens on `<home>/ssh-agent.sock` and
        `SSH_AUTH_SOCK` points at it
      '';

      extraArgs = mkOption {
        type = types.listOf types.str;
        default = [ ];
        description = "Extra arguments for `dern agent start --foreground`.";
      };
    };

    desktop = {
      enable = mkEnableOption "the Dern desktop app";

      package = mkOption {
        type = types.package;
        default = flakePackages.dern-desktop;
        defaultText = literalExpression "dern.packages.\${system}.dern-desktop";
        example = literalExpression "dern.packages.\${system}.dern-gpui";
        description = ''
          The desktop app: the Tauri app, or `dern-gpui` (Linux only), the
          GPUI client that will replace it.
        '';
      };
    };

    browserExtension = {
      enable = mkEnableOption ''
        the Dern browser extension's Native Messaging host for the browsers
        in {option}`programs.dern.browserExtension.browsers`
      '';

      package = mkOption {
        type = types.package;
        default = flakePackages.dern-browser-extension;
        defaultText = literalExpression "dern.packages.\${system}.dern-browser-extension";
        description = "The browser extension package.";
      };

      browsers = mkOption {
        type = types.listOf (types.enum (lib.attrNames hostDirectories));
        default = [
          "firefox"
          "chromium"
          "google-chrome"
          "brave"
        ];
        description = "Browsers to install the Native Messaging host manifest for.";
      };

      chromium = {
        loadUnpacked = mkOption {
          type = types.bool;
          default = false;
          description = ''
            Whether to load the extension into {option}`programs.chromium`
            with `--load-extension`. Google Chrome ignores that flag; there,
            use "Load unpacked" on `~/.local/share/dern/browser-extension/chrome`.
            A manifest key pins the extension's ID, so it stays paired with
            the agent across rebuilds.
          '';
        };

        extraExtensionIds = mkOption {
          type = types.listOf (types.strMatching "[a-p]{32}");
          default = [ ];
          description = ''
            Further Chromium extension IDs allowed to reach the agent, such as
            a store-installed build. The official build's pinned ID is always
            allowed.
          '';
        };
      };

      firefox = {
        profiles = mkOption {
          type = types.listOf types.str;
          default = [ ];
          example = [ "default" ];
          description = ''
            {option}`programs.firefox` profiles to install the extension into.
            The XPI is unsigned, so only Firefox Developer Edition, Nightly,
            ESR and unbranded builds load it, and only with
            {option}`programs.dern.browserExtension.firefox.allowUnsigned`.
          '';
        };

        allowUnsigned = mkOption {
          type = types.bool;
          default = false;
          description = ''
            Whether to set `xpinstall.signatures.required = false` in those
            profiles. This lets the profile load any unsigned add-on, not
            only Dern's.
          '';
        };

        extraExtensionIds = mkOption {
          type = types.listOf types.str;
          default = [ ];
          description = "Further Firefox add-on IDs allowed to reach the agent.";
        };
      };
    };
  };

  config = mkIf cfg.enable (mkMerge [
    {
      home.packages = [ cfg.package ] ++ lib.optional cfg.desktop.enable cfg.desktop.package;
      home.sessionVariables =
        lib.optionalAttrs (cfg.home != null) { DERN_HOME = cfg.home; }
        // lib.optionalAttrs (cfg.agent.enable && cfg.agent.sshAgent.enable) {
          SSH_AUTH_SOCK = sshSocket;
        };
    }

    (mkIf (cfg.agent.enable && isLinux) {
      systemd.user.services.dern-agent = {
        Unit = {
          Description = "Dern unlock agent";
          Documentation = [ "https://github.com/rawkode-academy/rawkode-academy/tree/main/projects/dern" ];
        };
        Service = {
          ExecStart = lib.escapeShellArgs ([ "${agentLauncher}" ] ++ agentArgs);
          Environment = lib.mapAttrsToList (name: value: "${name}=${value}") agentEnvironment;
          Restart = "on-failure";
        };
        Install.WantedBy = [ "default.target" ];
      };
    })

    (mkIf (cfg.agent.enable && isDarwin) {
      launchd.agents.dern-agent = {
        enable = true;
        config = {
          ProgramArguments = [ (lib.getExe cfg.package) ] ++ agentArgs;
          EnvironmentVariables = agentEnvironment;
          RunAtLoad = true;
          KeepAlive.SuccessfulExit = false;
          ProcessType = "Interactive";
        };
      };
    })

    (mkIf ext.enable {
      home.file =
        lib.listToAttrs (
          map (browser: {
            name = "${hostDirectories.${browser}.dir}/${hostFile}";
            value.source = "${nativeMessagingHost}/${hostDirectories.${browser}.source}/${hostFile}";
          }) ext.browsers
        )
        // {
          ".local/share/dern/browser-extension".source = "${ext.package}/share/dern/browser-extension";
        };

      programs.chromium.commandLineArgs = mkIf ext.chromium.loadUnpacked [
        "--load-extension=${ext.package.chromiumPath}"
      ];

      programs.firefox.profiles = lib.genAttrs ext.firefox.profiles (_: {
        extensions.packages = [ ext.package ];
        settings = mkIf ext.firefox.allowUnsigned { "xpinstall.signatures.required" = false; };
      });
    })

    {
      assertions = [
        {
          assertion = !(ext.enable && ext.chromium.loadUnpacked) || config.programs.chromium.enable;
          message = "programs.dern.browserExtension.chromium.loadUnpacked needs programs.chromium.enable.";
        }
        {
          assertion = !(ext.enable && ext.firefox.profiles != [ ]) || config.programs.firefox.enable;
          message = "programs.dern.browserExtension.firefox.profiles needs programs.firefox.enable.";
        }
      ];
    }
  ]);
}
