import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import test from 'node:test';

import {
  createServiceAccountJwt,
  parseServiceAccount,
  uploadBundleToPlay,
} from './publish-play.mjs';

function makeEphemeralServiceAccount() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', {
    modulusLength: 2048,
    publicKeyEncoding: { type: 'spki', format: 'pem' },
    privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
  });
  return {
    publicKey,
    rawJson: JSON.stringify({
      type: 'service_account',
      client_email: 'play-publisher@rawkode-academy.iam.gserviceaccount.com',
      private_key: privateKey.replace(/\n/g, '\\n'),
      token_uri: 'https://oauth2.googleapis.com/token',
    }),
  };
}

test('parseServiceAccount supports raw JSON and base64-encoded JSON', () => {
  const { rawJson } = makeEphemeralServiceAccount();
  const parsedRaw = parseServiceAccount(rawJson);
  assert.equal(parsedRaw.clientEmail, 'play-publisher@rawkode-academy.iam.gserviceaccount.com');
  assert.ok(parsedRaw.privateKey.includes('\n-----END PRIVATE KEY-----'));
  assert.equal(parsedRaw.tokenUri, 'https://oauth2.googleapis.com/token');

  const b64 = Buffer.from(rawJson, 'utf8').toString('base64');
  const parsedB64 = parseServiceAccount(b64);
  assert.deepEqual(parsedB64, parsedRaw);

  assert.throws(() => parseServiceAccount('   '), /empty/);
});

test('createServiceAccountJwt produces a valid RS256 signature verifiable with public key', () => {
  const { publicKey, rawJson } = makeEphemeralServiceAccount();
  const sa = parseServiceAccount(rawJson);
  const jwt = createServiceAccountJwt({
    clientEmail: sa.clientEmail,
    privateKey: sa.privateKey,
    nowSec: 1700000000,
  });

  const parts = jwt.split('.');
  assert.equal(parts.length, 3);

  const [headerB64, claimsB64, sigB64] = parts;
  const claims = JSON.parse(Buffer.from(claimsB64, 'base64url').toString('utf8'));
  assert.equal(claims.iss, sa.clientEmail);
  assert.equal(claims.exp, 1700003600);

  const verifier = crypto.createVerify('RSA-SHA256');
  verifier.update(`${headerB64}.${claimsB64}`);
  verifier.end();
  assert.equal(verifier.verify(publicKey, Buffer.from(sigB64, 'base64url')), true);
});

test('uploadBundleToPlay runs edit -> upload -> track -> commit in order', async () => {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url, method: init.method, body: init.body, headers: init.headers });
    if (url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-123' }), { status: 200 });
    }
    if (url.includes('/bundles?uploadType=media')) {
      return new Response(JSON.stringify({ versionCode: 42 }), { status: 200 });
    }
    if (url.endsWith('/tracks/internal')) {
      const payload = JSON.parse(init.body);
      assert.equal(payload.releases[0].status, 'completed');
      assert.deepEqual(payload.releases[0].versionCodes, ['42']);
      assert.equal(payload.releases[0].name, 'abc123');
      return new Response(JSON.stringify({ track: 'internal' }), { status: 200 });
    }
    if (url.endsWith('/edits/edit-123:commit')) {
      return new Response(JSON.stringify({ id: 'edit-123' }), { status: 200 });
    }
    return new Response('unexpected', { status: 500 });
  };

  const result = await uploadBundleToPlay({
    packageName: 'academy.rawkode.sough',
    aabBytes: Buffer.from('fake-aab-zip-bytes'),
    track: 'internal',
    status: 'auto',
    releaseName: 'abc123',
    accessToken: 'tok-xyz',
    fetchImpl,
  });

  assert.deepEqual(result, {
    editId: 'edit-123',
    versionCode: '42',
    track: 'internal',
    status: 'completed',
  });
  assert.equal(calls.length, 4);
  assert.equal(calls[0].method, 'POST');
  assert.equal(calls[1].headers['Content-Type'], 'application/octet-stream');
  assert.equal(calls[2].method, 'PUT');
  assert.equal(calls[3].method, 'POST');
});

test('uploadBundleToPlay falls back to draft when status=auto hits Play draft-app error', async () => {
  const trackStatuses = [];
  const logs = [];
  const fetchImpl = async (url, init = {}) => {
    if (url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-999' }), { status: 200 });
    }
    if (url.includes('/bundles?uploadType=media')) {
      return new Response(JSON.stringify({ versionCode: 7 }), { status: 200 });
    }
    if (url.endsWith('/tracks/internal')) {
      const payload = JSON.parse(init.body);
      const st = payload.releases[0].status;
      trackStatuses.push(st);
      if (st === 'completed') {
        return new Response(
          JSON.stringify({
            error: {
              code: 400,
              message: 'Only releases with status draft may be created on draft app.',
            },
          }),
          { status: 400 },
        );
      }
      return new Response(JSON.stringify({ track: 'internal' }), { status: 200 });
    }
    if (url.endsWith('/edits/edit-999:commit')) {
      return new Response(JSON.stringify({ id: 'edit-999' }), { status: 200 });
    }
    return new Response('unexpected', { status: 500 });
  };

  const result = await uploadBundleToPlay({
    packageName: 'academy.rawkode.sough',
    aabBytes: Buffer.from('fake-aab'),
    track: 'internal',
    status: 'auto',
    accessToken: 'tok-xyz',
    fetchImpl,
    logger: { log: (msg) => logs.push(msg) },
  });

  assert.deepEqual(trackStatuses, ['completed', 'draft']);
  assert.equal(result.status, 'draft');
  assert.equal(logs.length, 1);
});

test('uploadBundleToPlay falls back to draft when status=auto hits the draft-app error at commit', async () => {
  const trackStatuses = [];
  let commits = 0;
  const fetchImpl = async (url, init = {}) => {
    if (url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-555' }), { status: 200 });
    }
    if (url.includes('/bundles?uploadType=media')) {
      return new Response(JSON.stringify({ versionCode: 9 }), { status: 200 });
    }
    if (url.endsWith('/tracks/internal')) {
      trackStatuses.push(JSON.parse(init.body).releases[0].status);
      return new Response(JSON.stringify({ track: 'internal' }), { status: 200 });
    }
    if (url.endsWith('/edits/edit-555:commit')) {
      commits += 1;
      if (trackStatuses.at(-1) === 'completed') {
        return new Response(
          JSON.stringify({
            error: { code: 400, message: 'Only releases with status draft may be created on draft app.' },
          }),
          { status: 400 },
        );
      }
      return new Response(JSON.stringify({ id: 'edit-555' }), { status: 200 });
    }
    return new Response('unexpected', { status: 500 });
  };

  const result = await uploadBundleToPlay({
    packageName: 'academy.rawkode.sough',
    aabBytes: Buffer.from('fake-aab'),
    track: 'internal',
    status: 'auto',
    accessToken: 'tok-xyz',
    fetchImpl,
    logger: { log: () => {} },
  });

  assert.deepEqual(trackStatuses, ['completed', 'draft']);
  assert.equal(commits, 2);
  assert.equal(result.status, 'draft');
});
