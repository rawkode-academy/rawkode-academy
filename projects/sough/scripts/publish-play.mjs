#!/usr/bin/env node
/**
 * Zero-dependency Google Play Android Publisher API v3 uploader for Sough.
 *
 * Uses Node 24's built-in `node:crypto` + native `fetch` to mint a short-lived
 * OAuth 2.0 JWT assertion from a Google Play service account JSON key, upload an
 * `.aab` bundle, assign it to a track (`internal`, `alpha`, `beta`, `production`),
 * and commit the edit.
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
 * Uploads an Android App Bundle to Google Play via Android Publisher API v3.
 */
export async function uploadBundleToPlay({
  packageName,
  aabBytes,
  track = 'internal',
  status = 'auto',
  releaseName,
  releaseNotes,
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

  // 2. Upload AAB bundle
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

  // 3. Assign bundle to track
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

  // 4. Commit edit (a custom method: `:commit`, not `/commit`)
  const commitEdit = () =>
    fetchImpl(`${apiBase}/edits/${encodeURIComponent(editId)}:commit`, {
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

  if (!commitRes.ok) {
    throw new Error(`Failed to commit Play edit ${editId} (${commitRes.status}): ${commitData.text}`);
  }

  return { editId, versionCode, track, status: effectiveStatus };
}

export function parseCliArgs(argv) {
  const opts = {
    packageName: 'academy.rawkode.sough',
    aabPath: '',
    track: 'internal',
    status: 'auto',
    releaseName: undefined,
    releaseNotes: undefined,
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
      'Usage: publish-play.mjs --aab <path> [--package academy.rawkode.sough] [--track internal] [--status auto|completed|draft|halted|inProgress] [--release-name <name>] [--release-notes <text>] [--service-account-file <path>] [--dry-run]',
    );
    return;
  }
  if (!opts.aabPath) {
    throw new Error('--aab <path> is required.');
  }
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
      const sa = parseServiceAccount(rawCreds);
      console.log(
        `[dry-run] Would upload ${opts.aabPath} (${aabBytes.length} bytes) to ${opts.packageName} track="${opts.track}" status="${opts.status}" as ${sa.clientEmail}.`,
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
    track: opts.track,
    status: opts.status,
    releaseName: opts.releaseName,
    releaseNotes: opts.releaseNotes,
    accessToken,
  });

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
