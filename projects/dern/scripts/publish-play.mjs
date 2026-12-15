#!/usr/bin/env node
/**
 * Zero-dependency Google Play Android Publisher API v3 uploader for Dern.
 *
 * Uses Node 24's built-in `node:crypto` + native `fetch` to mint a short-lived
 * OAuth 2.0 JWT assertion from a Google Play service account JSON key, upload an
 * `.aab` bundle, assign it to a track (`internal`, `alpha`, `beta`, `production`,
 * `cutover`), and commit the edit.
 *
 * Before uploading it lists the bundles Play has seen and refuses a versionCode
 * that is not above the highest of them. With `--validate-only` it validates
 * the edit and deletes it instead of committing, so nothing reaches a track.
 */
import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const ANDROID_PUBLISHER_SCOPE = 'https://www.googleapis.com/auth/androidpublisher';
const DEFAULT_TOKEN_URI = 'https://oauth2.googleapis.com/token';
const VALID_STATUSES = new Set(['auto', 'completed', 'draft', 'halted', 'inProgress']);

function base64UrlEncode(input) {
  return Buffer.from(input)
    .toString('base64')
    .replace(/=+$/g, '')
    .replace(/\+/g, '-')
    .replace(/\//g, '_');
}

/**
 * Parses a Google Cloud service account key from either raw JSON or base64 JSON.
 */
export function parseServiceAccount(raw) {
  if (typeof raw !== 'string' || !raw.trim()) {
    throw new Error('Service account JSON payload is empty.');
  }
  const trimmed = raw.trim();
  const decoded = trimmed.startsWith('{')
    ? trimmed
    : Buffer.from(trimmed.replace(/\s+/g, ''), 'base64').toString('utf8').trim();

  let parsed;
  try {
    parsed = JSON.parse(decoded);
  } catch (err) {
    throw new Error(`Invalid service account JSON: ${err.message}`);
  }

  if (!parsed || typeof parsed !== 'object') {
    throw new Error('Service account key must be a JSON object.');
  }
  if (typeof parsed.client_email !== 'string' || !parsed.client_email.trim()) {
    throw new Error('Service account JSON is missing client_email.');
  }
  if (typeof parsed.private_key !== 'string' || !parsed.private_key.includes('PRIVATE KEY')) {
    throw new Error('Service account JSON is missing a valid private_key.');
  }

  return {
    clientEmail: parsed.client_email.trim(),
    privateKey: parsed.private_key.replace(/\\n/g, '\n'),
    tokenUri:
      typeof parsed.token_uri === 'string' && parsed.token_uri.trim()
        ? parsed.token_uri.trim()
        : DEFAULT_TOKEN_URI,
  };
}

/**
 * Signs an RS256 OAuth 2.0 JWT assertion for the Google Play Developer API.
 */
export function createServiceAccountJwt({
  clientEmail,
  privateKey,
  scope = ANDROID_PUBLISHER_SCOPE,
  tokenUri = DEFAULT_TOKEN_URI,
  nowSec = Math.floor(Date.now() / 1000),
}) {
  const header = base64UrlEncode(JSON.stringify({ alg: 'RS256', typ: 'JWT' }));
  const claims = base64UrlEncode(
    JSON.stringify({
      iss: clientEmail,
      scope,
      aud: tokenUri,
      iat: nowSec,
      exp: nowSec + 3600,
    }),
  );
  const signingInput = `${header}.${claims}`;
  const signer = crypto.createSign('RSA-SHA256');
  signer.update(signingInput);
  signer.end();
  const signature = base64UrlEncode(signer.sign(privateKey));
  return `${signingInput}.${signature}`;
}

async function readJsonOrText(res) {
  const text = await res.text();
  if (!text) return { text: '', json: null };
  try {
    return { text, json: JSON.parse(text) };
  } catch {
    return { text, json: null };
  }
}

export async function fetchAccessToken({ serviceAccount, fetchImpl = fetch }) {
  const assertion = createServiceAccountJwt({
    clientEmail: serviceAccount.clientEmail,
    privateKey: serviceAccount.privateKey,
    tokenUri: serviceAccount.tokenUri,
  });

  const body = new URLSearchParams({
    grant_type: 'urn:ietf:params:oauth:grant-type:jwt-bearer',
    assertion,
  });

  const res = await fetchImpl(serviceAccount.tokenUri, {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body: body.toString(),
  });

  const parsed = await readJsonOrText(res);
  if (!res.ok) {
    throw new Error(`Google OAuth token exchange failed (${res.status}): ${parsed.text}`);
  }
  const token = parsed.json?.access_token;
  if (typeof token !== 'string' || !token) {
    throw new Error('Google OAuth token response did not include access_token.');
  }
  return token;
}

/**
 * The highest versionCode among the bundles in a Play edit, which lists every
 * bundle the app has uploaded, or 0 when there is none.
 */
export function highestVersionCode(bundlesResponse) {
  const bundles = Array.isArray(bundlesResponse?.bundles) ? bundlesResponse.bundles : [];
  return bundles.reduce((highest, bundle) => {
    const code = Number(bundle?.versionCode);
    if (!Number.isSafeInteger(code)) {
      throw new Error(`Play listed a bundle without a numeric versionCode: ${JSON.stringify(bundle)}`);
    }
    return Math.max(highest, code);
  }, 0);
}

function parseVersionCode(value) {
  const text = String(value ?? '');
  const code = Number(text);
  if (!/^[0-9]+$/.test(text) || !Number.isSafeInteger(code) || code <= 0) {
    throw new Error(`Invalid versionCode "${text}": expected a positive whole number.`);
  }
  return code;
}

/**
 * Uploads an Android App Bundle to Google Play via Android Publisher API v3.
 *
 * `versionCode` is the bundle's own versionCode (from its manifest): the upload
 * is refused unless it is above every bundle Play has seen, and Play must
 * report the same code back. With `validateOnly` the edit is validated and then
 * deleted, never committed.
 */
export async function uploadBundleToPlay({
  packageName,
  aabBytes,
  versionCode: expectedVersionCode,
  track = 'internal',
  status = 'auto',
  releaseName,
  releaseNotes,
  validateOnly = false,
  accessToken,
  fetchImpl = fetch,
  logger = console,
}) {
  if (!VALID_STATUSES.has(status)) {
    throw new Error(
      `Invalid status "${status}". Expected one of: ${Array.from(VALID_STATUSES).join(', ')}.`,
    );
  }
  if (!packageName || !aabBytes || aabBytes.length === 0) {
    throw new Error('packageName and non-empty aabBytes are required.');
  }
  const expectedCode = parseVersionCode(expectedVersionCode);

  const pkg = encodeURIComponent(packageName);
  const trk = encodeURIComponent(track);
  const apiBase = `https://androidpublisher.googleapis.com/androidpublisher/v3/applications/${pkg}`;
  const uploadBase = `https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications/${pkg}`;

  // 1. Create edit
  const editRes = await fetchImpl(`${apiBase}/edits`, {
    method: 'POST',
    headers: {
      Authorization: `Bearer ${accessToken}`,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({}),
  });
  const editData = await readJsonOrText(editRes);
  if (!editRes.ok || !editData.json?.id) {
    throw new Error(`Failed to open Play edit (${editRes.status}): ${editData.text}`);
  }
  const editId = String(editData.json.id);
  const editUrl = `${apiBase}/edits/${encodeURIComponent(editId)}`;

  // Discards the edit, so nothing in it reaches Play.
  const deleteEdit = async () => {
    const res = await fetchImpl(editUrl, {
      method: 'DELETE',
      headers: { Authorization: `Bearer ${accessToken}` },
    });
    if (!res.ok) {
      const data = await readJsonOrText(res);
      throw new Error(`Failed to delete Play edit ${editId} (${res.status}): ${data.text}`);
    }
  };

  // Every step after this runs inside the edit. When one fails, the
  // uncommitted edit is deleted, so a refused or failed run leaves nothing
  // behind in Play.
  let editDeleted = false;
  const discardEdit = async () => {
    if (editDeleted) return;
    editDeleted = true;
    await deleteEdit();
  };
  try {
    // 2. Refuse a versionCode Play has already seen, or one below it
    const listRes = await fetchImpl(`${editUrl}/bundles`, {
      method: 'GET',
      headers: { Authorization: `Bearer ${accessToken}` },
    });
    const listData = await readJsonOrText(listRes);
    if (!listRes.ok) {
      throw new Error(`Failed to list the bundles Play has seen (${listRes.status}): ${listData.text}`);
    }
    const highest = highestVersionCode(listData.json);
    if (expectedCode <= highest) {
      throw new Error(
        `Refusing to upload versionCode ${expectedCode}: Play has already seen versionCode ${highest}, and Play only accepts a higher one.`,
      );
    }
    logger.log(`Uploading versionCode ${expectedCode} (highest on Play: ${highest}).`);

    // 3. Upload AAB bundle
    const uploadRes = await fetchImpl(
      `${uploadBase}/edits/${encodeURIComponent(editId)}/bundles?uploadType=media`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${accessToken}`,
          'Content-Type': 'application/octet-stream',
        },
        body: aabBytes,
      },
    );
    const bundleData = await readJsonOrText(uploadRes);
    if (!uploadRes.ok || bundleData.json?.versionCode == null) {
      throw new Error(`Failed to upload AAB bundle (${uploadRes.status}): ${bundleData.text}`);
    }
    const versionCode = String(bundleData.json.versionCode);
    if (versionCode !== String(expectedCode)) {
      throw new Error(
        `Play read versionCode ${versionCode} from the uploaded bundle, not ${expectedCode}.`,
      );
    }

    // 4. Assign bundle to track
    const putTrack = async (trackStatus) => {
      const release = {
        versionCodes: [versionCode],
        status: trackStatus,
        ...(releaseName ? { name: releaseName } : {}),
        ...(releaseNotes ? { releaseNotes: [{ language: 'en-US', text: releaseNotes }] } : {}),
      };

      return fetchImpl(
        `${apiBase}/edits/${encodeURIComponent(editId)}/tracks/${trk}`,
        {
          method: 'PUT',
          headers: {
            Authorization: `Bearer ${accessToken}`,
            'Content-Type': 'application/json',
          },
          body: JSON.stringify({ track, releases: [release] }),
        },
      );
    };

    let effectiveStatus = status === 'auto' ? 'completed' : status;
    let trackRes = await putTrack(effectiveStatus);
    let trackData = await readJsonOrText(trackRes);

    if (
      !trackRes.ok &&
      status === 'auto' &&
      trackRes.status === 400 &&
      /draft/i.test(trackData.text)
    ) {
      logger.log(
        'Play Console rejected completed release on a draft app; retrying with status="draft".',
      );
      effectiveStatus = 'draft';
      trackRes = await putTrack('draft');
      trackData = await readJsonOrText(trackRes);
    }

    if (!trackRes.ok) {
      throw new Error(
        `Failed to update Play track "${track}" with status "${effectiveStatus}" (${trackRes.status}): ${trackData.text}`,
      );
    }

    // 5. Commit the edit, or with validateOnly validate it (custom methods:
    // `:commit` and `:validate`, not `/commit`)
    const commitEdit = () =>
      fetchImpl(`${editUrl}:${validateOnly ? 'validate' : 'commit'}`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${accessToken}` },
      });

    let commitRes = await commitEdit();
    let commitData = await readJsonOrText(commitRes);

    // Play can refuse a completed release on a draft app at commit rather than
    // at the track update.
    if (
      !commitRes.ok &&
      status === 'auto' &&
      effectiveStatus !== 'draft' &&
      commitRes.status === 400 &&
      /draft/i.test(commitData.text)
    ) {
      logger.log(
        'Play Console rejected committing a completed release on a draft app; retrying with status="draft".',
      );
      effectiveStatus = 'draft';
      trackRes = await putTrack('draft');
      trackData = await readJsonOrText(trackRes);
      if (!trackRes.ok) {
        throw new Error(
          `Failed to update Play track "${track}" with status "draft" (${trackRes.status}): ${trackData.text}`,
        );
      }
      commitRes = await commitEdit();
      commitData = await readJsonOrText(commitRes);
    }

    if (validateOnly) {
      if (!commitRes.ok) {
        throw new Error(`Play refused to validate edit ${editId} (${commitRes.status}): ${commitData.text}`);
      }
      // Validated, and never committed.
      await discardEdit();
      return { editId, versionCode, track, status: effectiveStatus, validateOnly: true };
    }

    if (!commitRes.ok) {
      throw new Error(`Failed to commit Play edit ${editId} (${commitRes.status}): ${commitData.text}`);
    }

    return { editId, versionCode, track, status: effectiveStatus, validateOnly: false };

  } catch (err) {
    try {
      await discardEdit();
    } catch (deleteErr) {
      logger.log(deleteErr instanceof Error ? deleteErr.message : String(deleteErr));
    }
    throw err;
  }
}

export function parseCliArgs(argv) {
  const opts = {
    packageName: 'academy.rawkode.dern',
    aabPath: '',
    track: 'internal',
    status: 'auto',
    releaseName: undefined,
    releaseNotes: undefined,
    versionCode: undefined,
    validateOnly: false,
    serviceAccountFile: process.env.GOOGLE_PLAY_SERVICE_ACCOUNT_PATH || undefined,
    dryRun: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for argument ${arg}`);
      }
      i += 1;
      return argv[i];
    };
    switch (arg) {
      case '--package':
        opts.packageName = next();
        break;
      case '--aab':
        opts.aabPath = next();
        break;
      case '--track':
        opts.track = next();
        break;
      case '--status':
        opts.status = next();
        break;
      case '--release-name':
        opts.releaseName = next();
        break;
      case '--release-notes':
        opts.releaseNotes = next();
        break;
      case '--service-account-file':
        opts.serviceAccountFile = next();
        break;
      case '--version-code':
        opts.versionCode = next();
        break;
      case '--validate-only':
        opts.validateOnly = true;
        break;
      case '--dry-run':
        opts.dryRun = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      default:
        throw new Error(`Unknown option: ${arg}`);
    }
  }
  return opts;
}

export async function main(argv = process.argv.slice(2)) {
  const opts = parseCliArgs(argv);
  if (opts.help) {
    console.log(
      'Usage: publish-play.mjs --aab <path> --version-code <n> [--validate-only] [--package academy.rawkode.dern] [--track internal] [--status auto|completed|draft|halted|inProgress] [--release-name <name>] [--release-notes <text>] [--service-account-file <path>] [--dry-run]',
    );
    return;
  }
  if (!opts.aabPath) {
    throw new Error('--aab <path> is required.');
  }
  const versionCode = parseVersionCode(opts.versionCode);
  if (!VALID_STATUSES.has(opts.status)) {
    throw new Error(
      `Invalid --status "${opts.status}". Expected: ${Array.from(VALID_STATUSES).join(', ')}.`,
    );
  }

  const aabBytes = await fs.readFile(opts.aabPath);
  const rawCreds = opts.serviceAccountFile
    ? await fs.readFile(opts.serviceAccountFile, 'utf8')
    : process.env.GOOGLE_PLAY_SERVICE_ACCOUNT_JSON;

  if (opts.dryRun) {
    if (rawCreds) {
      // Parse to fail early on malformed credentials, but log nothing from them.
      parseServiceAccount(rawCreds);
      console.log(
        `[dry-run] Would upload ${opts.aabPath} (${aabBytes.length} bytes) to ${opts.packageName} track="${opts.track}" status="${opts.status}" with the provided service account.`,
      );
    } else {
      console.log(
        `[dry-run] Verified AAB ${opts.aabPath} (${aabBytes.length} bytes) for ${opts.packageName} track="${opts.track}" status="${opts.status}" (no credentials provided).`,
      );
    }
    return;
  }

  if (!rawCreds) {
    throw new Error(
      'Provide Google Play service account JSON via GOOGLE_PLAY_SERVICE_ACCOUNT_JSON or --service-account-file / GOOGLE_PLAY_SERVICE_ACCOUNT_PATH.',
    );
  }

  const serviceAccount = parseServiceAccount(rawCreds);
  const accessToken = await fetchAccessToken({ serviceAccount });
  const result = await uploadBundleToPlay({
    packageName: opts.packageName,
    aabBytes,
    versionCode,
    track: opts.track,
    status: opts.status,
    releaseName: opts.releaseName,
    releaseNotes: opts.releaseNotes,
    validateOnly: opts.validateOnly,
    accessToken,
  });

  if (result.validateOnly) {
    console.log(
      `Validated ${opts.packageName} versionCode=${result.versionCode} on track="${result.track}" (status="${result.status}"); edit ${result.editId} deleted without committing.`,
    );
    return;
  }
  console.log(
    `Published ${opts.packageName} versionCode=${result.versionCode} to track="${result.track}" (status="${result.status}", editId=${result.editId}).`,
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main().catch((err) => {
    console.error(err instanceof Error ? err.message : String(err));
    process.exit(1);
  });
}
