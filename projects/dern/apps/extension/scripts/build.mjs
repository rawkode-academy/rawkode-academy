import { build } from "esbuild";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

// The public half of an RSA key that pins the unpacked Chromium extension's
// ID, so a rebuild or a new install path keeps the ID that dern-nmh and
// dern-agent allow, and the agent pairing survives. Its private key was
// destroyed after generation: nothing is signed with it. Chromium derives the
// ID from SHA-256 over this DER SubjectPublicKeyInfo.
export const CHROMIUM_EXTENSION_KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAmABkDFakualna/9Mi0Rug8qyBpYN/BvMRGTacf5HOBD/nKM1yqpPSv/mvWnYK8SpPLMvCxuoXcSZhnV5j/XOkdGqu7bo7r5gOd4TbL7xuIWGkLWDz3gTJwnd/YEsRiUdrh0EJSb+viDtANVxR3HYlw7tvMvhmYkWPqEoI2r7Dwm4hCX0k/NczD6HMLnlGftRKDckYoJ3zn9QU078PIhHxlEw96ZEaABXbkEbSqZnkeU4tgGxiE+KMAciWpgXh68csDIsIV/t8A6NlKVglUGgxXcyl3xA6pXttW9oyg8o3ri7mTNmTxYUcFYVJooUxJPhdpCjxnDBK+9jexYiUj4KQwIDAQAB";
export const CHROMIUM_EXTENSION_ID = "lknjbncofofgcgdcdkaenhcpljimjhoa";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const distDir = path.join(rootDir, "dist");

const baseManifest = JSON.parse(
  fs.readFileSync(path.join(rootDir, "manifest.json"), "utf8")
);

function assertStrictManifestCsp(manifest, targetName) {
  const csp = manifest?.content_security_policy?.extension_pages ?? "";
  if (!csp.includes("script-src 'self'") || !csp.includes("object-src 'none'")) {
    throw new Error(
      `${targetName} manifest CSP missing strict script-src 'self' / object-src 'none': ${csp}`
    );
  }
  if (/unsafe-inline|unsafe-eval|http:\/\/|https:\/\//i.test(csp)) {
    throw new Error(`${targetName} manifest CSP contains forbidden directive: ${csp}`);
  }
}

function copyDir(src, dst) {
  fs.mkdirSync(dst, { recursive: true });
  for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
    const s = path.join(src, entry.name);
    const d = path.join(dst, entry.name);
    if (entry.isDirectory()) {
      copyDir(s, d);
    } else {
      fs.copyFileSync(s, d);
    }
  }
}

async function bundleTarget(targetName, outDir, manifest) {
  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(outDir, { recursive: true });

  await build({
    entryPoints: {
      background: path.join(rootDir, "src/background/serviceWorker.ts"),
      popup: path.join(rootDir, "src/popup/popup.ts"),
      fillConfirm: path.join(rootDir, "src/confirm/fillConfirmMain.ts")
    },
    outdir: outDir,
    bundle: true,
    format: "esm",
    platform: "browser",
    target: ["chrome120", "firefox128", "safari17"],
    sourcemap: false,
    minify: true,
    legalComments: "none",
    define: {
      "process.env.NODE_ENV": '"production"'
    }
  });

  await build({
    entryPoints: {
      contentMain: path.join(rootDir, "src/content/contentMain.ts"),
      pageWebAuthn: path.join(rootDir, "src/content/pageWebAuthn.ts")
    },
    outdir: outDir,
    bundle: true,
    format: "iife",
    platform: "browser",
    target: ["chrome120", "firefox128", "safari17"],
    sourcemap: false,
    minify: true,
    legalComments: "none",
    define: {
      "process.env.NODE_ENV": '"production"'
    }
  });

  fs.copyFileSync(
    path.join(rootDir, "src/popup/popup.html"),
    path.join(outDir, "popup.html")
  );
  fs.copyFileSync(
    path.join(rootDir, "src/popup/popup.css"),
    path.join(outDir, "popup.css")
  );
  fs.copyFileSync(
    path.join(rootDir, "src/confirm/fillConfirm.html"),
    path.join(outDir, "fillConfirm.html")
  );
  fs.copyFileSync(
    path.join(rootDir, "src/confirm/fillConfirm.css"),
    path.join(outDir, "fillConfirm.css")
  );
  copyDir(path.join(rootDir, "assets"), path.join(outDir, "assets"));

  assertStrictManifestCsp(manifest, targetName);
  fs.writeFileSync(
    path.join(outDir, "manifest.json"),
    JSON.stringify(manifest, null, 2) + "\n",
    "utf8"
  );
}

export async function buildAll() {
  fs.mkdirSync(distDir, { recursive: true });

  const chromeManifest = { ...structuredClone(baseManifest), key: CHROMIUM_EXTENSION_KEY };
  const firefoxManifest = {
    ...structuredClone(baseManifest),
    // Firefox has no use_dynamic_url; its moz-extension:// origin is already a
    // per-install UUID.
    web_accessible_resources: baseManifest.web_accessible_resources.map(
      ({ use_dynamic_url: _dynamic, ...entry }) => entry
    ),
    background: {
      scripts: ["background.js"],
      type: "module"
    },
    browser_specific_settings: {
      gecko: {
        id: "dern@rawkode.academy",
        strict_min_version: "128.0"
      }
    }
  };

  await bundleTarget("chrome", path.join(distDir, "chrome"), chromeManifest);
  await bundleTarget("firefox", path.join(distDir, "firefox"), firefoxManifest);

  console.log("Built Dern MV3 bundles:");
  console.log(` - ${path.join(distDir, "chrome")}`);
  console.log(` - ${path.join(distDir, "firefox")}`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
  buildAll().catch((err) => {
    console.error(err);
    process.exit(1);
  });
}
