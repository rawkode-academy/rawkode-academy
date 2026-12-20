# Evaluates programs.dern with every option on, against stand-ins for the
# Home Manager options it sets, and builds the Native Messaging host it
# configures. Home Manager itself is not an input of this flake, so this
# checks the module's own options, types and wiring, not Home Manager's.
{
  lib,
  pkgs,
  module,
}:
let
  anything = lib.mkOption {
    type = lib.types.anything;
    default = { };
  };
  homeManagerStandIns = {
    options = {
      assertions = lib.mkOption {
        type = lib.types.listOf lib.types.unspecified;
        default = [ ];
      };
      home = {
        homeDirectory = lib.mkOption { type = lib.types.str; };
        packages = lib.mkOption {
          type = lib.types.listOf lib.types.package;
          default = [ ];
        };
        sessionVariables = lib.mkOption {
          type = lib.types.attrsOf lib.types.str;
          default = { };
        };
        file = lib.mkOption {
          type = lib.types.attrsOf (
            lib.types.submodule { options.source = lib.mkOption { type = lib.types.str; }; }
          );
          default = { };
        };
      };
      systemd.user.services = anything;
      launchd.agents = anything;
      programs.chromium = {
        enable = lib.mkOption {
          type = lib.types.bool;
          default = false;
        };
        commandLineArgs = lib.mkOption {
          type = lib.types.listOf lib.types.str;
          default = [ ];
        };
      };
      programs.firefox = {
        enable = lib.mkOption {
          type = lib.types.bool;
          default = false;
        };
        profiles = anything;
      };
    };
  };

  evaluated = lib.evalModules {
    modules = [
      homeManagerStandIns
      module
      {
        _module.args.pkgs = pkgs;
        home.homeDirectory = "/home/dern";
        programs.chromium.enable = true;
        programs.firefox.enable = true;
        programs.dern = {
          enable = true;
          agent.idleTtl = "15m";
          agent.sshAgent.enable = true;
          desktop.enable = true;
          browserExtension = {
            enable = true;
            chromium.loadUnpacked = true;
            firefox.profiles = [ "default" ];
          };
        };
      }
    ];
  };
  inherit (evaluated) config;

  failed = map (a: a.message) (lib.filter (a: !a.assertion) config.assertions);
  hostFile = ".mozilla/native-messaging-hosts/academy.rawkode.dern.json";
  host = config.home.file.${hostFile}.source;
  service = config.systemd.user.services.dern-agent;
in
assert lib.assertMsg (failed == [ ]) (lib.concatStringsSep "\n" failed);
assert lib.assertMsg
  (lib.hasInfix "--ssh-sock /home/dern/.dern/ssh-agent.sock" service.Service.ExecStart)
  "agent ExecStart";
assert lib.assertMsg (
  config.home.sessionVariables.SSH_AUTH_SOCK == "/home/dern/.dern/ssh-agent.sock"
) "SSH_AUTH_SOCK";
pkgs.runCommand "dern-home-manager-module-check" { nativeBuildInputs = [ pkgs.jq ]; } ''
  # The Firefox manifest names the wrapped host, which allows the unpacked
  # Chromium build and points at the agent's Dern home.
  path=$(jq -er .path ${host})
  jq -e '.allowed_extensions == ["dern@rawkode.academy"]' ${host}
  grep -q 'DERN_HOME.*/home/dern/.dern' "$path"
  grep -q 'DERN_NMH_ALLOWED_ORIGINS.*chrome-extension://[a-p]\{32\}/,dern@rawkode.academy' "$path"
  ${lib.optionalString (
    !lib.hasInfix "DERN_NMH_ALLOWED_ORIGINS=chrome-extension://" (
      lib.concatStringsSep " " service.Service.Environment
    )
  ) "echo 'agent service lacks the extension origins' >&2; exit 1"}
  touch $out
''
