{ pkgs }:
let
  # Match the pinned @playwright/test, which needs these exact downloads.
  # Nixpkgs 4bc69b57b6fcb77304813077672217c4f677232f, pkgs/development/web/playwright.
  # Keep the repository toolchain and use its standard Linux patching.
  components = pkgs.playwright-driver.components;
  chromium = (components.chromium-headless-shell.override {
    browserVersion = "153.0.8010.12";
    revision = "1243";
  }).overrideAttrs (old: {
    src = old.src.overrideAttrs {
      outputHash = "sha256-GLqqZOwtnJig+ZCIT8FYsIxZGSFTmRwLbqNXeSOdJXA=";
    };
  });
  ffmpeg = (components.ffmpeg.override { revision = "1011"; }).overrideAttrs {
    outputHash = "sha256-AWTiui+ccKHxsIaQSgc5gWCJT5gYwIWzAEqSuKgVqZU=";
  };
in
pkgs.linkFarm "arcade-browsers" {
  chromium_headless_shell-1243 = chromium;
  ffmpeg-1011 = ffmpeg;
  "fonts.conf" = pkgs.makeFontsConf {
    fontDirectories = [ pkgs.dejavu_fonts pkgs.liberation_ttf ];
    impureFontDirectories = [ ];
    includes = [ ];
  };
}
