// The native clients carry no cryptography of their own: Shamir sharing,
// one-time codes, SSH key generation and their primitives run in Rust
// (dern-core, through dern-mobile or the agent), so a fix lands once. This
// scans the Kotlin, Swift and GPUI sources for the obvious signs of a
// client-side implementation (design-core WP-C7). It runs in the android,
// iOS bindings and GPUI tasks.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))

// Each platform's own sources. UniFFI's generated bindings (ios/Generated,
// and the Kotlin under build/) only call into Rust, so they are skipped.
const platforms = {
  android: { directories: ['apps/android', 'apps/flutter/android'], extensions: ['.kt', '.kts', '.java'] },
  ios: { directories: ['ios'], extensions: ['.swift', '.m', '.h'] },
  gpui: { directories: ['apps/desktop-gpui'], extensions: ['.rs'] },
}
const skipped = new Set(['build', 'Generated', 'target', '.gradle', '.build', 'DerivedData'])

// What an implementation looks like, as opposed to calling the Rust one.
const forbidden = [
  // Shamir: the field, its polynomial and the interpolation.
  { what: 'GF(256) arithmetic', pattern: /\bgf_?\(?(256|2\^8)\)?/i },
  { what: 'the AES field polynomial 0x11b', pattern: /\b0x11b\b/i },
  { what: 'Lagrange interpolation', pattern: /lagrange/i },
  // A function named for the operation (a composable such as ShamirScreen
  // starts with a capital and is fine).
  { what: 'a Shamir split or combine', pattern: /\b(fun|func|fn)\s+`?(shamir\w*|split_?[sS]ecret|combine_?[sS]hares)\s*[(<]/ },
  // One-time codes: HMAC-SHA1 and a TOTP or HOTP function.
  { what: 'HMAC-SHA1', pattern: /hmac_?sha_?1|Insecure\.SHA1|kCCHmacAlgSHA1|Hmac\s*<\s*Sha1/i },
  { what: 'a TOTP or HOTP function', pattern: /\b(fun|func|fn)\s+`?(totp|hotp)(_?(at|now|code|generate|compute))?\s*[(<]/i },
  { what: 'a TOTP or HOTP generator', pattern: /\b(fun|func|fn)\s+`?(generate|compute|calculate)_?(totp|hotp)/i },
  // SSH keys: writing the private key format.
  { what: 'an OpenSSH private key writer', pattern: /openssh-key-v1/ },
  // Rust crates that would carry the same in the GPUI client.
  { what: 'a crypto crate in the GPUI client', pattern: /\b(totp_rs|vsss_rs|ml_dsa|ssh_key|ed25519_dalek)::/ },
]

const sources = ({ directories, extensions }) =>
  directories.flatMap(directory =>
    readdirSync(join(root, directory), { recursive: true })
      .filter(path => extensions.some(extension => path.endsWith(extension)))
      .filter(path => !path.split(sep).some(part => skipped.has(part)))
      .map(path => join(root, directory, path)))

// Every forbidden line in `text`, with its line number.
export const findings = text =>
  text.split('\n').flatMap((line, index) =>
    forbidden
      .filter(({ pattern }) => pattern.test(line))
      .map(({ what }) => `${index + 1}: ${what}: ${line.trim()}`))

for (const [platform, spec] of Object.entries(platforms)) {
  test(`the ${platform} client implements no cryptography`, () => {
    const files = sources(spec)
    assert.ok(files.length > 0, `expected ${platform} sources`)
    const found = files.flatMap(path =>
      findings(readFileSync(path, 'utf8')).map(finding => `${relative(root, path)}:${finding}`))
    assert.deepEqual(found, [], 'call the Rust export instead:\n' + found.join('\n'))
  })
}

test('the check finds the obvious implementations and passes calls into Rust', () => {
  for (const implementation of [
    'private fun gfMul(a: Int, b: Int): Int = gf256[a]',
    'x = (x shl 1) xor 0x11B',
    'func lagrangeAtZero(_ xs: [UInt8]) -> UInt8 {',
    'fun shamirSplit(secret: ByteArray): List<String> {',
    'val mac = Mac.getInstance("HmacSHA1")',
    'let mac = HMAC<Insecure.SHA1>.authenticationCode(for: counter, using: key)',
    'fun totp(secret: ByteArray, time: Long): String {',
    'func generateTOTP(secret: Data) -> String {',
    'out.write("openssh-key-v1\\u0000".toByteArray())',
    'let code = totp_rs::TOTP::new(algorithm, 6, 1, 30, secret)?;',
  ]) {
    assert.notDeepEqual(findings(implementation), [], implementation)
  }
  for (const call of [
    'val code = client.totpCode(vault, item)',
    'suspend fun totps(client: DernClient): List<TotpEntry> = mutex.withLock {',
    'fun ShamirScreen(viewModel: RecoveryViewModel) {',
    'val split = client.shamirSplit(secret, threshold.toUInt(), total.toUInt())',
    'let matrix = try qrMatrix(text: share.encoded)',
    'private fun showConfirmTotp(item: ItemDetail) {',
  ]) {
    assert.deepEqual(findings(call), [], call)
  }
})
