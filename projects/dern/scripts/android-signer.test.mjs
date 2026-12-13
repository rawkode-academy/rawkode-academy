import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

const source = path => readFileSync(new URL(path, import.meta.url), 'utf8')

test('Android pins a reviewed certificate from the Dern domain configuration', () => {
  const android = source('../apps/flutter/android/app/src/main/kotlin/academy/rawkode/dern/RecoveryResponse.kt')
  const pin = android.match(/const val PLAY_SHA256 = "([0-9A-F:]+)"/)?.[1]
  assert.match(pin, /^(?:[0-9A-F]{2}:){31}[0-9A-F]{2}$/)

  // Compare checked-in literals without provisioning the DNS provider on Android runners.
  const config = source('../../../infrastructure/dns/dern.cue').replace(/\/\/[^\n]*/g, '')
  const list = config.match(/_dernLinks:\s*#DernLinks\s*&\s*\{\s*fingerprints:\s*\[([^\]]*)\]/)?.[1]
  assert.ok(list, 'expected explicit reviewed Play fingerprints in dern.cue')
  assert.ok(list.split(',').some(value => value.trim() === JSON.stringify(pin)),
    'review the Android pin before removing a Play certificate')
})
