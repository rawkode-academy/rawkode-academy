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
  android: { directories: ['apps/android'], extensions: ['.kt', '.kts', '.java'] },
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
  // A wrapper whose whole body, on its declaration line, calls the Rust
  // export (`totp_now` or `totp_code` in the bindings) is not one.
  { what: 'a TOTP or HOTP function', pattern: /\b(fun|func|fn)\s+`?(totp|hotp)(_?(at|now|code|generate|compute))?\s*[(<]/i, delegable: true },
  { what: 'a TOTP or HOTP generator', pattern: /\b(fun|func|fn)\s+`?(generate|compute|calculate)_?(totp|hotp)/i, delegable: true },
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

// A one-line function whose body only calls the bindings' one-time code
// export: a Kotlin expression body (`fun totpNow(...) = ...totpNow(...)`) or
// a Swift or Rust body closed on the same line. A body that does more than
// call into Rust needs more than one line, or names HMAC-SHA1, and is
// still found. An interface member with no body (the next line opens
// none) implements nothing either.
const declaration =
  /^\s*(?:(?:public|private|internal|protected|override|suspend|open|actual|static|async|pub(?:\([\w:]+\))?)\s+)*(?:fun|func|fn)\s+`?\w+`?\s*(?:<[^>]*>)?\([^()]*\)\s*(?:(?:async\s+)?(?:throws\s+)?(?::|->)\s*[\w.<>?, :]+?)?\s*(?:=\s*(?<expression>.+)|\{\s*(?:return\s+)?(?<block>.+?)\s*\}\s*)$/
const bindingCall = /\b(?:totpNow|totpCode|totp_now|totp_code)\s*\(/
const bodiless =
  /^\s*(?:(?:public|private|internal|protected|suspend|abstract)\s+)*fun\s+`?\w+`?\s*\([^()]*\)\s*(?::\s*[\w.<>?, ]+)?\s*$/
export const delegatesToRust = (line, next = '') => {
  if (bodiless.test(line)) return !/^\s*[{=]/.test(next)
  const match = declaration.exec(line)
  if (!match) return false
  const body = match.groups.expression ?? match.groups.block
  return bindingCall.test(body) && !/[;]/.test(body)
}

// Test fakes that override a client's one-time code call with a canned
// answer and compute nothing. Each entry names one file and the exact
// declaration line, so an edit to the line is checked again.
const fakes = new Map([
  [
    'apps/android/platform/src/testUniffi/kotlin/academy/rawkode/dern/autofill/SheetReleaseTest.kt',
    'override suspend fun totpCode(vault: String, item: String): TotpCode = onTotpCode()',
  ],
  [
    'apps/android/feature/vaults/src/test/kotlin/academy/rawkode/dern/feature/vaults/ItemDetailFakes.kt',
    'override suspend fun totpNow(secret: String): TotpCode {',
  ],
  [
    'apps/android/feature/vaults/src/test/kotlin/academy/rawkode/dern/feature/vaults/VaultsFakes.kt',
    'override suspend fun totpCode(vault: String, itemId: String): String {',
  ],
  [
    'apps/android/app/src/test/kotlin/academy/rawkode/dern/root/FeatureRoutesTest.kt',
    'override suspend fun totpCode(vault: String, itemId: String): String = throw DernFailure.Failed("no")',
  ],
])
const isFake = (path, finding) => {
  const line = fakes.get(path.split(sep).join('/'))
  return line !== undefined && finding.endsWith(`: a TOTP or HOTP function: ${line}`)
}

// Every forbidden line in `text`, with its line number.
export const findings = text => {
  const lines = text.split('\n')
  const following = index => lines.slice(index + 1).find(line => line.trim() !== '') ?? ''
  return lines.flatMap((line, index) =>
    forbidden
      .filter(({ pattern }) => pattern.test(line))
      .filter(({ delegable }) => !(delegable && delegatesToRust(line, following(index))))
      .map(({ what }) => `${index + 1}: ${what}: ${line.trim()}`))
}

for (const [platform, spec] of Object.entries(platforms)) {
  test(`the ${platform} client implements no cryptography`, () => {
    const files = sources(spec)
    assert.ok(files.length > 0, `expected ${platform} sources`)
    const found = files.flatMap(path =>
      findings(readFileSync(path, 'utf8'))
        .filter(finding => !isFake(relative(root, path), finding))
        .map(finding => `${relative(root, path)}:${finding}`))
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
    // Named like a delegation, but the body is not only a call into Rust.
    'fun totpNow(secret: String): TotpCode {',
    'fun totpNow(secret: String): TotpCode = hotp(secret, counter())',
    'fun totpCode(secret: String) = run { val counter = now() / 30; totpNow(secret) }; mac(secret)',
    'func totpCode(_ secret: String) -> String { let c = counter(); return totpNow(secret) }',
    'fun totpNow(secret: String): TotpCode\n{\n    return hotp(secret, counter())\n}',
    'fun totpNow(secret: String): TotpCode\n    = hotp(secret, counter())',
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
    // One-line wrappers over the export, as the design names them.
    'interface DernFunctions {\n    fun totpNow(totp: String): TotpCode\n}',
    'override fun totpNow(totp: String): TotpCode = academy.rawkode.dern.core.totpNow(totp)',
    'suspend fun totpNow(totp: String): TotpCode = function(CallKind.Secret) { it.totpNow(totp) }',
    'suspend fun totpCode(vault: String, item: String): TotpCode = client.totpCode(vault, item)',
    'func totpCode(vault: String, item: String) async throws -> TotpCode { try await client.totpCode(vault: vault, item: item) }',
    'pub fn totp_code(&self, vault: &str, item: &str) -> Result<TotpCode> { self.client.totp_code(vault, item) }',
  ]) {
    assert.deepEqual(findings(call), [], call)
  }
})
