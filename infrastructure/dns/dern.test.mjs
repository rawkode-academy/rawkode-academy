// Run with node --test infrastructure/dns/dern.test.mjs and CUE on PATH.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

function evaluate(expression) {
  const result = execFileSync('cue', ['export', '.', '-e', expression], {
    cwd: new URL('.', import.meta.url),
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  return JSON.parse(result)
}

function configuration(fingerprints) {
  return '(#DernLinks & {fingerprints: ' + JSON.stringify(fingerprints) + '})'
}

async function loadWorker(source) {
  return (await import('data:text/javascript,' + encodeURIComponent(source))).default
}

const url = 'https://dern.rawkode.academy/.well-known/assetlinks.json'
const cert = Array(32).fill('AB').join(':')

test('the Android recovery pin is authorized by the production domain', () => {
  const source = readFileSync(new URL(
    '../../projects/dern/apps/flutter/android/app/src/main/kotlin/academy/rawkode/dern/RecoveryResponse.kt',
    import.meta.url,
  ), 'utf8')
  const pin = source.match(/const val PLAY_SHA256 = "([0-9A-F:]+)"/)?.[1]
  assert.ok(pin, 'Android must pin the reviewed Play app signing certificate')
  assert.ok(evaluate('_dernLinks.fingerprints').includes(pin), 'review the Android pin before removing a signer')
})

test('the custom domain depends on the Worker and only serves the association path', async () => {
  const domain = evaluate('infrastructure.resources.dern_passkey_domain.configuration')
  assert.equal(domain.hostname, new URL(url).hostname)
  assert.equal(domain.service.cuenvOutput.name, 'dern_assetlinks')
  const worker = await loadWorker(evaluate('infrastructure.resources.dern_assetlinks.configuration.content'))
  const result = worker.fetch(new Request(url))
  assert.equal(result.status, 200)
  assert.equal(result.headers.get('content-type'), 'application/json')
  const statements = await result.json()
  assert.ok(statements.length > 0, 'production must authorize a Play signing certificate')
  assert.deepEqual(statements, evaluate('_dernLinks.statements'))
  assert.equal(worker.fetch(new Request(url + '/')).status, 404)
  assert.equal(worker.fetch(new Request(url.replace('dern.', 'other.'))).status, 404)
  assert.equal(worker.fetch(new Request(url, {method: 'POST'})).status, 405)
  const head = worker.fetch(new Request(url, {method: 'HEAD'}))
  assert.equal(head.status, 200)
  assert.equal(head.body, null)
})

test('no certificate grants no access, and only reviewed certificates are associated', async () => {
  const other = cert.replaceAll('AB', 'CD')
  for (const fingerprints of [[], [cert], [cert, other]]) {
    const worker = await loadWorker(evaluate(configuration(fingerprints)).source)
    assert.deepEqual(await worker.fetch(new Request(url)).json(), fingerprints.map(fingerprint => ({
      relation: [
        'delegate_permission/common.handle_all_urls',
        'delegate_permission/common.get_login_creds',
      ],
      target: {
        namespace: 'android_app',
        package_name: 'academy.rawkode.dern',
        sha256_cert_fingerprints: [fingerprint],
      },
    })))
  }
  for (const invalid of [[cert, cert], ['*'], [cert.slice(3)], [cert.toLowerCase()]]) {
    assert.throws(() => evaluate(configuration(invalid)))
  }
})
