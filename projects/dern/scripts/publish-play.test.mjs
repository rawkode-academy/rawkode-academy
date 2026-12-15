import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import test from 'node:test';

import {
  createServiceAccountJwt,
  highestVersionCode,
  parseCliArgs,
  parseServiceAccount,
  uploadBundleToPlay,
} from './publish-play.mjs';

// Play's edits.bundles.list response for an app that has seen these codes.
const bundleList = (...codes) =>
  new Response(
    JSON.stringify({
      kind: 'androidpublisher#bundlesListResponse',
      bundles: codes.map((versionCode) => ({ versionCode, sha256: 'x' })),
    }),
    { status: 200 },
  );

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
    if (url.endsWith('/edits/edit-123/bundles')) {
      return bundleList(40, 41);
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
    packageName: 'academy.rawkode.dern',
    aabBytes: Buffer.from('fake-aab-zip-bytes'),
    versionCode: 42,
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
    validateOnly: false,
  });
  assert.equal(calls.length, 5);
  assert.equal(calls[0].method, 'POST');
  assert.equal(calls[1].method, 'GET');
  assert.equal(calls[2].headers['Content-Type'], 'application/octet-stream');
  assert.equal(calls[3].method, 'PUT');
  assert.equal(calls[4].method, 'POST');
  assert.ok(calls[4].url.endsWith(':commit'));
});

test('uploadBundleToPlay falls back to draft when status=auto hits Play draft-app error', async () => {
  const trackStatuses = [];
  const logs = [];
  const fetchImpl = async (url, init = {}) => {
    if (url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-999' }), { status: 200 });
    }
    if (url.endsWith('/bundles')) {
      return bundleList();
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
    packageName: 'academy.rawkode.dern',
    aabBytes: Buffer.from('fake-aab'),
    versionCode: 7,
    track: 'internal',
    status: 'auto',
    accessToken: 'tok-xyz',
    fetchImpl,
    logger: { log: (msg) => logs.push(msg) },
  });

  assert.deepEqual(trackStatuses, ['completed', 'draft']);
  assert.equal(result.status, 'draft');
  assert.equal(logs.filter((msg) => /draft/.test(msg)).length, 1);
});

test('uploadBundleToPlay falls back to draft when status=auto hits the draft-app error at commit', async () => {
  const trackStatuses = [];
  let commits = 0;
  const fetchImpl = async (url, init = {}) => {
    if (url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-555' }), { status: 200 });
    }
    if (url.endsWith('/bundles')) {
      return bundleList(8);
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
    packageName: 'academy.rawkode.dern',
    aabBytes: Buffer.from('fake-aab'),
    versionCode: 9,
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

// A fake Play API that records every call. `highest` is the versionCodes Play
// has seen; `uploaded` is the code Play reads from the uploaded bundle.
function fakePlay({ seen = [], uploaded, validateStatus = 200, listStatus = 200 } = {}) {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const method = init.method ?? 'GET';
    calls.push({ url, method });
    if (method === 'POST' && url.endsWith('/edits')) {
      return new Response(JSON.stringify({ id: 'edit-1' }), { status: 200 });
    }
    if (method === 'GET' && url.endsWith('/edits/edit-1/bundles')) {
      return listStatus === 200 ? bundleList(...seen) : new Response('denied', { status: listStatus });
    }
    if (method === 'POST' && url.includes('/bundles?uploadType=media')) {
      return new Response(JSON.stringify({ versionCode: uploaded }), { status: 200 });
    }
    if (method === 'PUT' && url.includes('/tracks/')) {
      return new Response(JSON.stringify({}), { status: 200 });
    }
    if (method === 'POST' && url.endsWith('/edits/edit-1:validate')) {
      return new Response(validateStatus === 200 ? '{}' : 'invalid', { status: validateStatus });
    }
    if (method === 'POST' && url.endsWith('/edits/edit-1:commit')) {
      return new Response('{}', { status: 200 });
    }
    if (method === 'DELETE' && url.endsWith('/edits/edit-1')) {
      return new Response(null, { status: 204 });
    }
    return new Response(`unexpected ${method} ${url}`, { status: 500 });
  };
  return { calls, fetchImpl };
}

const upload = (fetchImpl, overrides = {}) =>
  uploadBundleToPlay({
    packageName: 'academy.rawkode.dern',
    aabBytes: Buffer.from('fake-aab'),
    versionCode: 200,
    track: 'internal',
    status: 'completed',
    accessToken: 'tok',
    fetchImpl,
    logger: { log: () => {} },
    ...overrides,
  });

const methods = (calls) => calls.map(({ url, method }) => `${method} ${url.replace(/^.*\/applications\/[^/]+/, '')}`);

test('highestVersionCode reads the highest code Play lists, or 0 for none', () => {
  assert.equal(highestVersionCode({ bundles: [{ versionCode: 3 }, { versionCode: 170 }, { versionCode: 12 }] }), 170);
  assert.equal(highestVersionCode({}), 0);
  assert.equal(highestVersionCode({ bundles: [] }), 0);
  assert.throws(() => highestVersionCode({ bundles: [{ sha1: 'x' }] }), /numeric versionCode/);
});

test('uploadBundleToPlay refuses a versionCode equal to the highest Play has seen, without uploading', async () => {
  const play = fakePlay({ seen: [150, 200], uploaded: 200 });
  await assert.rejects(upload(play.fetchImpl, { versionCode: 200 }), /Refusing to upload versionCode 200: Play has already seen versionCode 200/);
  assert.deepEqual(methods(play.calls), ['POST /edits', 'GET /edits/edit-1/bundles', 'DELETE /edits/edit-1']);
});

test('uploadBundleToPlay refuses a versionCode below the highest Play has seen', async () => {
  const play = fakePlay({ seen: [250], uploaded: 200 });
  await assert.rejects(upload(play.fetchImpl, { versionCode: 200 }), /Play has already seen versionCode 250/);
  assert.ok(!play.calls.some(({ url }) => url.includes('uploadType=media')));
});

test('uploadBundleToPlay refuses to upload when Play cannot list its bundles', async () => {
  const play = fakePlay({ listStatus: 403, uploaded: 200 });
  await assert.rejects(upload(play.fetchImpl), /Failed to list the bundles Play has seen \(403\)/);
  assert.ok(!play.calls.some(({ url }) => url.includes('uploadType=media')));
  assert.equal(play.calls.at(-1).method, 'DELETE');
});

test('uploadBundleToPlay requires the bundle versionCode', async () => {
  const play = fakePlay({ uploaded: 200 });
  await assert.rejects(upload(play.fetchImpl, { versionCode: undefined }), /Invalid versionCode/);
  await assert.rejects(upload(play.fetchImpl, { versionCode: '12a' }), /Invalid versionCode/);
  assert.equal(play.calls.length, 0);
});

test('uploadBundleToPlay deletes the edit when Play reads a different versionCode', async () => {
  const play = fakePlay({ seen: [100], uploaded: 201 });
  await assert.rejects(upload(play.fetchImpl, { versionCode: 200 }), /Play read versionCode 201 from the uploaded bundle, not 200/);
  assert.equal(play.calls.at(-1).method, 'DELETE');
  assert.ok(!play.calls.some(({ url }) => url.endsWith(':commit')));
});

test('validate-only validates the edit and deletes it without committing', async () => {
  const play = fakePlay({ seen: [150], uploaded: 200 });
  const result = await upload(play.fetchImpl, { validateOnly: true, track: 'cutover' });
  assert.equal(result.validateOnly, true);
  assert.equal(result.track, 'cutover');
  assert.deepEqual(methods(play.calls), [
    'POST /edits',
    'GET /edits/edit-1/bundles',
    'POST /edits/edit-1/bundles?uploadType=media',
    'PUT /edits/edit-1/tracks/cutover',
    'POST /edits/edit-1:validate',
    'DELETE /edits/edit-1',
  ]);
});

test('validate-only reports a validation failure, deletes the edit and never commits', async () => {
  const play = fakePlay({ seen: [150], uploaded: 200, validateStatus: 400 });
  await assert.rejects(upload(play.fetchImpl, { validateOnly: true }), /Play refused to validate edit edit-1 \(400\): invalid/);
  assert.equal(play.calls.at(-1).method, 'DELETE');
  assert.ok(!play.calls.some(({ url }) => url.endsWith(':commit')));
});

test('parseCliArgs reads --version-code and --validate-only', () => {
  const opts = parseCliArgs(['--aab', 'app.aab', '--version-code', '201', '--validate-only', '--track', 'cutover']);
  assert.equal(opts.versionCode, '201');
  assert.equal(opts.validateOnly, true);
  assert.equal(opts.track, 'cutover');
  assert.equal(parseCliArgs(['--aab', 'app.aab']).validateOnly, false);
});
