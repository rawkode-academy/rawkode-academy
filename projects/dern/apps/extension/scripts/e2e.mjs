#!/usr/bin/env node
// Loads the built Chromium extension (dist/chrome) into a real Chromium and
// checks that, with no permission granted, Dern runs no code on web pages:
//
//  - the installed manifest asks for no host permission and declares no
//    content scripts;
//  - the service worker has registered no content scripts;
//  - on a login page, `navigator.credentials` is the browser's own and no
//    Dern UI element appears when a password field takes focus.
//
// Run `npm run build` first. Needs Playwright's Chromium: set
// DERN_CHROMIUM to a Chromium binary, or have `playwright` installed.
import http from "node:http";
import os from "node:os";
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const here = path.dirname(fileURLToPath(import.meta.url));
const extensionDir = path.resolve(here, "..", "dist", "chrome");
if (!fs.existsSync(path.join(extensionDir, "manifest.json"))) {
  console.error(`No build at ${extensionDir}; run npm run build first.`);
  process.exit(2);
}

const loginPage = `<!doctype html>
<html><head><title>Sign in</title></head>
<body>
  <form action="/login" method="post">
    <input id="user" name="username" autocomplete="username">
    <input id="pass" name="password" type="password" autocomplete="current-password">
    <button type="submit">Sign in</button>
  </form>
</body></html>`;

const server = http.createServer((_req, res) => {
  res.writeHead(200, { "content-type": "text/html" });
  res.end(loginPage);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const port = server.address().port;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "dern-e2e-"));
const context = await chromium.launchPersistentContext(profile, {
  // The full Chromium in new headless mode; the headless shell loads no extensions.
  channel: process.env.DERN_CHROMIUM ? undefined : "chromium",
  headless: true,
  executablePath: process.env.DERN_CHROMIUM || undefined,
  args: [
    `--disable-extensions-except=${extensionDir}`,
    `--load-extension=${extensionDir}`
  ]
});

const failures = [];
function check(ok, what) {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures.push(what);
}

try {
  const worker =
    context.serviceWorkers()[0] ?? (await context.waitForEvent("serviceworker", { timeout: 15_000 }));

  const state = await worker.evaluate(async () => {
    const manifest = chrome.runtime.getManifest();
    const permissions = await chrome.permissions.getAll();
    const registered = await chrome.scripting.getRegisteredContentScripts();
    return {
      hostPermissions: manifest.host_permissions ?? [],
      contentScripts: manifest.content_scripts ?? [],
      grantedOrigins: permissions.origins ?? [],
      registered: registered.map((s) => s.id)
    };
  });
  check(state.hostPermissions.length === 0, "the manifest asks for no host permission");
  check(state.contentScripts.length === 0, "the manifest declares no content scripts");
  check(state.grantedOrigins.length === 0, "no origin is granted after install");
  check(state.registered.length === 0, "no content script is registered after install");

  // Both the loopback name the optional permission covers and an address.
  for (const host of ["localhost", "127.0.0.1"]) {
    const page = await context.newPage();
    await page.goto(`http://${host}:${port}/`);
    await page.focus("#pass");
    await page.keyboard.type("x");
    await page.waitForTimeout(500);
    const seen = await page.evaluate(() => ({
      nativeGet: Function.prototype.toString.call(navigator.credentials.get).includes("[native code]"),
      nativeCreate: Function.prototype.toString
        .call(navigator.credentials.create)
        .includes("[native code]"),
      portals: document.querySelectorAll("dern-ui-portal").length
    }));
    check(seen.nativeGet && seen.nativeCreate, `${host}: navigator.credentials is the browser's own`);
    check(seen.portals === 0, `${host}: no Dern UI is added to the page`);
    await page.close();
  }
} finally {
  await context.close();
  server.close();
  fs.rmSync(profile, { recursive: true, force: true });
}

if (failures.length > 0) {
  console.error(`${failures.length} check(s) failed`);
  process.exit(1);
}
console.log("all checks passed");
