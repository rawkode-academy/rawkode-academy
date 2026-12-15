// scripts/android-verify-bundle.sh is the last gate before a bundle reaches
// Google Play. These tests build small fixture bundles with the real Android
// tools (aapt2, d8, the NDK's clang, bundletool, jarsigner) and check that
// the script passes a good one and fails each bad one. Run inside the Nix
// dev shell, which provides the tools.
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { X509Certificate } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const script = join(root, 'scripts/android-verify-bundle.sh')

const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT
const newest = directory => readdirSync(directory).sort((a, b) => a.localeCompare(b, undefined, { numeric: true })).at(-1)
const required = (value, what) => {
  assert.ok(value, `${what} is not set: run inside the Nix dev shell (nix develop)`)
  return value
}

const floor = 500
const storePassword = 'fixture-password'

let work
let buildTools
let androidJar
let clangDirectory
let expectedCertificate
const libraries = {}
const dexFiles = {}

const run = (command, args, options = {}) => execFileSync(command, args, { stdio: ['ignore', 'pipe', 'pipe'], ...options })

// A shared library for one ABI, linked with the given maximum page size.
const library = (abi, pageSize, name) => {
  const compiler = { 'arm64-v8a': 'aarch64-linux-android28-clang', 'armeabi-v7a': 'armv7a-linux-androideabi28-clang' }[abi]
  const source = join(work, 'native.c')
  const output = join(work, 'native', `${abi}-${pageSize}`, name)
  mkdirSync(join(output, '..'), { recursive: true })
  run(join(clangDirectory, compiler), ['-shared', '-fPIC', '-o', output, source, `-Wl,-z,max-page-size=${pageSize}`, `-Wl,-z,common-page-size=${pageSize}`])
  return output
}

// A classes.dex holding the given Java classes ({ 'pkg.Name': source }).
const dex = (name, classes) => {
  const sources = join(work, 'java', name, 'src')
  const classesDirectory = join(work, 'java', name, 'classes')
  const output = join(work, 'java', name, 'dex')
  mkdirSync(classesDirectory, { recursive: true })
  mkdirSync(output, { recursive: true })
  const files = Object.entries(classes).map(([className, body]) => {
    const file = join(sources, `${className.replaceAll('.', '/')}.java`)
    mkdirSync(join(file, '..'), { recursive: true })
    writeFileSync(file, body)
    return file
  })
  run('javac', ['--release', '17', '-d', classesDirectory, ...files])
  const classFiles = readdirSync(classesDirectory, { recursive: true })
    .filter(path => path.endsWith('.class'))
    .map(path => join(classesDirectory, path))
  run(join(buildTools, 'd8'), ['--release', '--min-api', '28', '--lib', androidJar, '--output', output, ...classFiles])
  return join(output, 'classes.dex')
}

const dernClient = 'package academy.rawkode.dern.core;\npublic class DernClient {}\n'
// What JNA and UniFFI look up by name at run time, as the generated bindings
// and JNA declare it, and as R8 leaves it under the keep rules.
const jna = {
  'com.sun.jna.Native': 'package com.sun.jna;\npublic final class Native { public static void register(Class<?> type, String library) {} }\n',
  'com.sun.jna.Pointer': 'package com.sun.jna;\npublic class Pointer { protected long peer; }\n',
  'com.sun.jna.Structure': 'package com.sun.jna;\npublic abstract class Structure { protected java.util.List<String> getFieldOrder() { return null; } }\n',
  'com.sun.jna.Callback': 'package com.sun.jna;\npublic interface Callback {}\n',
}
const bindings = (rustBufferFields, nativeName) => ({
  ...jna,
  'academy.rawkode.dern.core.DernClient': dernClient,
  'academy.rawkode.dern.core.UniffiLib': `package academy.rawkode.dern.core;\npublic final class UniffiLib { public native long ${nativeName}(long size); public native void ffi_dern_mobile_rustbuffer_free(long buffer); }\n`,
  'academy.rawkode.dern.core.IntegrityCheckingUniffiLib': 'package academy.rawkode.dern.core;\npublic final class IntegrityCheckingUniffiLib { public native int ffi_dern_mobile_uniffi_contract_version(); }\n',
  'academy.rawkode.dern.core.RustBuffer': `package academy.rawkode.dern.core;\npublic class RustBuffer extends com.sun.jna.Structure { ${rustBufferFields.map(([type, name]) => `public ${type} ${name};`).join(' ')} }\n`,
  'academy.rawkode.dern.core.UniffiCallbackInterfaceLockListenerMethod0': 'package academy.rawkode.dern.core;\npublic interface UniffiCallbackInterfaceLockListenerMethod0 extends com.sun.jna.Callback { void callback(long handle); }\n',
  'academy.rawkode.dern.core.uniffiCallbackInterfaceLockListener': 'package academy.rawkode.dern.core;\npublic final class uniffiCallbackInterfaceLockListener { public static final class uniffiFree implements com.sun.jna.Callback { public void callback(long handle) {} } }\n',
})
const keptRustBuffer = [['long', 'capacity'], ['long', 'len'], ['com.sun.jna.Pointer', 'data']]
const mainActivity = 'package academy.rawkode.dern;\npublic class MainActivity {}\n'
const flutterActivity = 'package io.flutter.embedding.android;\npublic class FlutterActivity {}\n'

const manifest = ({ versionCode, permissions, allowBackup, cleartext, flutterEmbedding }) => `<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="academy.rawkode.dern"
    android:versionCode="${versionCode}"
    android:versionName="1.0.0">
    <uses-sdk android:minSdkVersion="28" android:targetSdkVersion="36" />
${permissions.map(permission => `    <uses-permission android:name="android.permission.${permission}" />`).join('\n')}
    <application android:allowBackup="${allowBackup}" android:usesCleartextTraffic="${cleartext}">
${flutterEmbedding ? '        <meta-data android:name="flutterEmbedding" android:value="2" />' : ''}
    </application>
</manifest>
`

const good = {
  versionCode: floor + 1,
  permissions: ['INTERNET'],
  allowBackup: false,
  cleartext: false,
  flutterEmbedding: false,
  dex: 'real',
  libraries: {
    'arm64-v8a': ['dern16k', 'jna16k'],
    'armeabi-v7a': ['dern16k', 'jna16k'],
  },
  sign: 'upload',
}

let fixtureCount = 0
// Builds a signed bundle from a fixture description and returns its path.
const bundle = overrides => {
  const fixture = { ...good, ...overrides }
  fixtureCount += 1
  const directory = join(work, 'fixtures', String(fixtureCount))
  const module = join(directory, 'module')
  mkdirSync(join(module, 'manifest'), { recursive: true })

  const manifestFile = join(directory, 'AndroidManifest.xml')
  writeFileSync(manifestFile, manifest(fixture))
  const linked = join(directory, 'linked')
  mkdirSync(linked)
  run(join(buildTools, 'aapt2'), ['link', '--proto-format', '--output-to-dir', '-o', linked, '--manifest', manifestFile, '-I', androidJar])
  cpSync(join(linked, 'AndroidManifest.xml'), join(module, 'manifest', 'AndroidManifest.xml'))
  if (existsSync(join(linked, 'resources.pb'))) {
    cpSync(join(linked, 'resources.pb'), join(module, 'resources.pb'))
  }

  mkdirSync(join(module, 'dex'), { recursive: true })
  cpSync(dexFiles[fixture.dex], join(module, 'dex', 'classes.dex'))

  for (const [abi, names] of Object.entries(fixture.libraries)) {
    mkdirSync(join(module, 'lib', abi), { recursive: true })
    for (const name of names) {
      const source = libraries[`${abi}/${name}`]
      cpSync(source, join(module, 'lib', abi, source.split('/').at(-1)))
    }
  }

  const moduleZip = join(directory, 'base.zip')
  run('jar', ['--create', '--no-manifest', '--file', moduleZip, '-C', module, '.'])
  const aab = join(directory, 'app.aab')
  run('bundletool', ['build-bundle', `--modules=${moduleZip}`, `--output=${aab}`])
  if (fixture.sign) {
    run('jarsigner', ['-keystore', join(work, `${fixture.sign}.jks`), '-storepass', storePassword, '-sigalg', 'SHA256withRSA', '-digestalg', 'SHA-256', aab, 'dern'])
  }
  return aab
}

const verify = aab => {
  const result = spawnSync('bash', [script, aab], {
    encoding: 'utf8',
    env: {
      ...process.env,
      DERN_VERSION_CODE_FLOOR: String(floor),
      ANDROID_UPLOAD_CERT_SHA256: expectedCertificate,
    },
  })
  return { status: result.status, output: `${result.stdout}${result.stderr}` }
}

const assertFails = (aab, pattern) => {
  const { status, output } = verify(aab)
  assert.equal(status, 1, `expected the check to fail:\n${output}`)
  assert.match(output, pattern)
}

before(() => {
  required(sdk, 'ANDROID_HOME')
  buildTools = join(sdk, 'build-tools', newest(join(sdk, 'build-tools')))
  androidJar = join(sdk, 'platforms', newest(join(sdk, 'platforms')), 'android.jar')
  const ndk = process.env.ANDROID_NDK_HOME || join(sdk, 'ndk', newest(join(sdk, 'ndk')))
  const prebuilt = join(ndk, 'toolchains', 'llvm', 'prebuilt')
  clangDirectory = join(prebuilt, readdirSync(prebuilt)[0], 'bin')

  work = mkdtempSync(join(tmpdir(), 'dern-verify-bundle-test-'))
  writeFileSync(join(work, 'native.c'), 'int dern_fixture(void) { return 1; }\n')

  for (const abi of ['arm64-v8a', 'armeabi-v7a']) {
    libraries[`${abi}/dern16k`] = library(abi, 16384, 'libdern_mobile.so')
    libraries[`${abi}/dern4k`] = library(abi, 4096, 'libdern_mobile.so')
    libraries[`${abi}/jna16k`] = library(abi, 16384, 'libjnidispatch.so')
    libraries[`${abi}/jna4k`] = library(abi, 4096, 'libjnidispatch.so')
  }

  dexFiles.real = dex('real', { ...bindings(keptRustBuffer, 'ffi_dern_mobile_rustbuffer_alloc'), 'academy.rawkode.dern.MainActivity': mainActivity })
  dexFiles.stub = dex('stub', { 'academy.rawkode.dern.MainActivity': mainActivity })
  dexFiles.flutter = dex('flutter', {
    ...bindings(keptRustBuffer, 'ffi_dern_mobile_rustbuffer_alloc'),
    'io.flutter.embedding.android.FlutterActivity': flutterActivity,
  })
  // What R8 does to the bindings without the keep rules: fields and native
  // methods renamed.
  dexFiles.renamed = dex('renamed', {
    ...bindings([['long', 'a'], ['long', 'b'], ['com.sun.jna.Pointer', 'c']], 'a'),
    'academy.rawkode.dern.MainActivity': mainActivity,
  })

  for (const name of ['upload', 'other']) {
    run('keytool', ['-genkeypair', '-keystore', join(work, `${name}.jks`), '-storepass', storePassword, '-keypass', storePassword, '-alias', 'dern', '-keyalg', 'RSA', '-keysize', '2048', '-validity', '1', '-dname', `CN=Dern fixture ${name}`])
  }
  const certificate = run('keytool', ['-exportcert', '-rfc', '-keystore', join(work, 'upload.jks'), '-storepass', storePassword, '-alias', 'dern'])
  expectedCertificate = new X509Certificate(certificate).fingerprint256
})

after(() => {
  if (work) rmSync(work, { recursive: true, force: true })
})

test('a bundle that meets every release check passes', () => {
  const { status, output } = verify(bundle({}))
  assert.equal(status, 0, output)
  assert.match(output, new RegExp(`versionCode ${floor + 1}`))
})

test('fails when libdern_mobile.so is missing from an ABI that ships JNA', () => {
  assertFails(bundle({ libraries: { 'arm64-v8a': ['dern16k', 'jna16k'], 'armeabi-v7a': ['jna16k'] } }), /armeabi-v7a.*libdern_mobile\.so/)
})

test('fails when a required ABI is missing altogether', () => {
  assertFails(bundle({ libraries: { 'arm64-v8a': ['dern16k', 'jna16k'] } }), /base\/lib\/armeabi-v7a\/libdern_mobile\.so is missing/)
})

test('fails when libdern_mobile.so is aligned to 4 KB pages', () => {
  assertFails(bundle({ libraries: { 'arm64-v8a': ['dern4k', 'jna16k'], 'armeabi-v7a': ['dern16k', 'jna16k'] } }), /arm64-v8a\/libdern_mobile\.so has a LOAD segment aligned to 0x1000/)
})

test('fails when libjnidispatch.so is aligned to 4 KB pages', () => {
  assertFails(bundle({ libraries: { 'arm64-v8a': ['dern16k', 'jna16k'], 'armeabi-v7a': ['dern16k', 'jna4k'] } }), /armeabi-v7a\/libjnidispatch\.so has a LOAD segment aligned to 0x1000/)
})

test('fails when the manifest asks for the camera', () => {
  assertFails(bundle({ permissions: ['INTERNET', 'CAMERA'] }), /asks for android\.permission\.CAMERA/)
})

test('fails when the manifest asks for the user dictionary or contacts', () => {
  const output = verify(bundle({ permissions: ['READ_USER_DICTIONARY', 'READ_CONTACTS'] })).output
  assert.match(output, /asks for android\.permission\.READ_USER_DICTIONARY/)
  assert.match(output, /asks for android\.permission\.READ_CONTACTS/)
})

test('fails when the manifest carries flutterEmbedding', () => {
  assertFails(bundle({ flutterEmbedding: true }), /flutterEmbedding/)
})

test('fails when backup or cleartext traffic is allowed', () => {
  const { status, output } = verify(bundle({ allowBackup: true, cleartext: true }))
  assert.equal(status, 1, output)
  assert.match(output, /android:allowBackup is "true"/)
  assert.match(output, /android:usesCleartextTraffic is "true"/)
})

test('fails when the DernClient class is missing (stub bindings)', () => {
  assertFails(bundle({ dex: 'stub' }), /lack academy\.rawkode\.dern\.core\.DernClient/)
})

test('fails when R8 renamed what JNA and UniFFI look up by name', () => {
  const { status, output } = verify(bundle({ dex: 'renamed' }))
  assert.equal(status, 1, output)
  assert.match(output, /lack Lacademy\/rawkode\/dern\/core\/RustBuffer;\.capacity under its own name/)
  assert.match(output, /lack Lacademy\/rawkode\/dern\/core\/UniffiLib;\.ffi_dern_mobile_rustbuffer_alloc under its own name/)
})

test('fails when the dex files contain Flutter classes', () => {
  assertFails(bundle({ dex: 'flutter' }), /io\.flutter classes/)
})

test('fails when the versionCode is at the floor', () => {
  assertFails(bundle({ versionCode: floor }), new RegExp(`versionCode ${floor} is not above DERN_VERSION_CODE_FLOOR ${floor}`))
})

test('fails when the bundle is signed by another key', () => {
  assertFails(bundle({ sign: 'other' }), /not the upload certificate/)
})

test('fails when the bundle is unsigned', () => {
  assertFails(bundle({ sign: false }), /not signed/)
})

test('fails closed without the floor or the expected certificate', () => {
  const aab = bundle({})
  const result = spawnSync('bash', [script, aab], {
    encoding: 'utf8',
    env: { ...process.env, DERN_VERSION_CODE_FLOOR: '', ANDROID_UPLOAD_CERT_SHA256: '' },
  })
  assert.equal(result.status, 1)
  assert.match(result.stderr, /DERN_VERSION_CODE_FLOOR must be set/)
  assert.match(result.stderr, /ANDROID_UPLOAD_CERT_SHA256 must be/)
})
