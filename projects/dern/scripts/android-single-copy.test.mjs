// The security-critical Android Kotlin has one home, apps/android. The
// Flutter Android app depends on that module and keeps only its own shell,
// so an audit fix is never made in one copy and missed in another.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const shared = join(root, 'apps/android')
const flutter = join(root, 'apps/flutter/android')

// Every Kotlin source under a directory, skipping build output.
const kotlinSources = directory =>
  readdirSync(directory, { recursive: true })
    .filter(path => path.endsWith('.kt'))
    .filter(path => !path.split(sep).includes('build'))
    .map(path => join(directory, path))

// The path below the `kotlin` source root: the package path and file name.
const packagePath = path => {
  const parts = path.split(sep)
  return parts.slice(parts.lastIndexOf('kotlin') + 1).join('/')
}

const digest = path => createHash('sha256').update(readFileSync(path)).digest('hex')

// Each app declares its own launcher activity under the one class name the
// shared module's settings, auto-lock and notifications point at
// (MAIN_ACTIVITY_CLASS). The two files share that path but not their code:
// the digest check below still fails on a copy.
const perAppPaths = new Set(['academy/rawkode/dern/MainActivity.kt'])

test('no Kotlin source exists in both apps/flutter/android and apps/android', () => {
  const sharedSources = kotlinSources(shared)
  assert.ok(sharedSources.length > 0, 'expected the shared Kotlin under apps/android')

  const sharedPaths = new Set(sharedSources.map(packagePath))
  const sharedDigests = new Map(sharedSources.map(path => [digest(path), path]))

  for (const path of kotlinSources(flutter)) {
    assert.ok(perAppPaths.has(packagePath(path)) || !sharedPaths.has(packagePath(path)),
      `${relative(root, path)} is also in apps/android: keep one copy, in apps/android`)
    const copy = sharedDigests.get(digest(path))
    assert.equal(copy, undefined,
      `${relative(root, path)} is a copy of ${copy && relative(root, copy)}`)
  }
})
