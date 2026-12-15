// The Android autofill, process-text and credential classes never read a
// secret themselves: Rust releases it to the target it fits, or after a
// recorded confirmation (`autofill_fill`, `autofill_fill_field`,
// `totp_code`, `CallerInfo`; design-core WP-C5, S13). This fails when a
// class under an `autofill` or `credential` package reads an item
// (`item(`), computes a one-time code from its secret (`totpNow(` /
// `totp_now(`), or makes any other call that hands back an item's secrets
// (a write or restore that returns the whole `ItemDetail`, a version diff,
// an attachment or an export). It also fails on any `client.` call that is
// not on the list below, so a new call is reviewed before a sheet makes it.
// It runs in the android task.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const directories = ['apps/android', 'apps/flutter/android']
const packages = ['autofill', 'credential']
const skipped = new Set(['build', 'generated', '.gradle'])

// Kotlin sources in the autofill and credential packages, skipping build
// output (the generated bindings declare `item(` and `totpNow(` themselves).
const sources = () =>
  directories.flatMap(directory =>
    readdirSync(join(root, directory), { recursive: true })
      .filter(path => path.endsWith('.kt'))
      .filter(path => !path.split(sep).some(part => skipped.has(part)))
      .filter(path => {
        const parts = path.split(sep)
        const kotlin = parts.lastIndexOf('kotlin')
        return kotlin >= 0 && parts.slice(kotlin + 1, -1).some(part => packages.includes(part))
      })
      .map(path => join(root, directory, path)))

// A call to one of `names` (camelCase or snake_case), not its declaration.
const call = names => new RegExp(`(?<!\\bfun\\s+\`?)\\b(?:${names.join('|')})\\s*\\(`)

// The calls that read a secret outside Rust's release rules.
const forbidden = [
  { what: 'an item read (call autofillFill, autofillFillField or autofillFields)', pattern: call(['item']) },
  { what: 'a one-time code from the secret (call totpCode or autofillFill)', pattern: call(['totpNow', 'totp_now']) },
  {
    what: 'a call that returns the whole item with its secrets (save through autofillUpdateLogin or createLogin)',
    pattern: call([
      'putItem', 'put_item', 'putRichItem', 'put_rich_item', 'putRenamedRichItem', 'put_renamed_rich_item',
      'restoreItemVersion', 'restore_item_version', 'itemVersionDiff', 'item_version_diff',
    ]),
  },
  {
    what: 'an attachment or export read (never from a sheet)',
    pattern: call([
      'downloadAttachment', 'download_attachment', 'exportDernBackup\\w*', 'export_dern_backup\\w*',
      'exportPasskeysCxf\\w*', 'export_passkeys_cxf\\w*', 'exportPlaintext\\w*', 'export_plaintext\\w*',
    ]),
  },
]

// The client calls the sheets may make: none returns a secret Rust did not
// release for the caller. Add a call here only once it is reviewed.
export const allowed = new Set([
  'assertPasskeyForCaller', 'assertPasskeyForCallerWithPresence', 'autofillCopyField', 'autofillFields',
  'autofillFill', 'autofillFillField', 'autofillUpdateLogin', 'cachedVaults', 'clearClipboard', 'copySecret',
  'createLogin', 'createPasskeyForCaller', 'createPasskeyForCallerWithPresence', 'creditCards', 'generatePassword',
  'identities', 'items', 'listPasskeys', 'logins', 'pinAppBinding', 'presenceKeyEnrolled', 'presenceKeyEnrolledIs',
  'status', 'totpCode', 'totpEntries', 'unlockFrom', 'unlockMethod', 'vaults', 'writableVaults',
])

// `text` with comments and the contents of string literals blanked, so a
// label such as "Choose an item (login)" or a comment naming the old call
// is not a finding. Line breaks are kept for the line numbers.
export const code = text =>
  text
    .replace(/\/\*[\s\S]*?\*\//g, comment => comment.replace(/[^\n]/g, ' '))
    .replace(/"""[\s\S]*?"""/g, literal => literal.replace(/[^\n]/g, ' '))
    .replace(/"(?:\\.|[^"\\\n])*"/g, literal => '"' + ' '.repeat(literal.length - 2) + '"')
    .replace(/\/\/[^\n]*/g, comment => ' '.repeat(comment.length))

// Every forbidden call in `text`, and every client call not allowed, with
// its line number.
export const findings = text =>
  code(text)
    .split('\n')
    .flatMap((line, index) => [
      ...forbidden
        .filter(({ pattern }) => pattern.test(line))
        .map(({ what }) => `${index + 1}: ${what}: ${line.trim()}`),
      ...[...line.matchAll(/\bclient\s*\.\s*(\w+)\s*\(/g)]
        .filter(([, name]) => !allowed.has(name))
        .map(([, name]) => `${index + 1}: client.${name} is not on the reviewed list: ${line.trim()}`),
    ])

test('no autofill or credential class reads a secret itself', () => {
  const files = sources()
  assert.ok(files.some(path => path.includes(`${sep}autofill${sep}`)), 'expected the autofill sources')
  assert.ok(files.some(path => path.includes(`${sep}credential${sep}`)), 'expected the credential sources')
  const found = files.flatMap(path =>
    findings(readFileSync(path, 'utf8')).map(finding => `${relative(root, path)}:${finding}`))
  assert.deepEqual(found, [], 'release secrets through Rust instead:\n' + found.join('\n'))
})

test('the check finds a direct item read or code and passes the Rust release calls', () => {
  for (const read of [
    'val detail = client.item(vault, name)',
    'runCatching { client.item(v.reference, trimmed) }.getOrNull()',
    'val detail = client.item (entry.vault, entry.name)',
    'with(client) { item(vault, name) }',
    'val code = totpNow(secret).code',
    'runCatching { academy.rawkode.dern.core.totpNow(raw).code }',
    'let code = totp_now(secret)',
    'val code = "x" + totpNow(raw).code // label',
    'val saved = client.putRichItem(vault, input)',
    'val saved = client.putItem(vault, input)',
    'client.putRenamedRichItem(vault, original, input).fields',
    'val restored = client.restoreItemVersion(vault, name, 3uL)',
    'val diff = client.itemVersionDiff(vault, name, 1uL, 2uL)',
    'with(client) { restoreItemVersion(vault, name, version) }',
    'let detail = put_rich_item(vault, input)',
    'val bytes = client.downloadAttachment(vault, name, blob)',
    'val backup = client.exportDernBackupWithReauth(ticket, password)',
    'client.searchItems(query)',
  ]) {
    assert.notDeepEqual(findings(read), [], read)
  }
  for (const release of [
    'val fill = client.autofillFill(target.vault, target.name, fillTarget, confirmation)',
    'val value = client.autofillFillField(item.vault, item.name, field.id, fillTarget, null)',
    'val choices = client.autofillFields(entry.vault, entry.name)',
    'val current = client.totpCode(target.vault, target.name)',
    'client.items(v.reference).map { it.name }',
    'client.pinAppBinding(entry.vault, entry.name, pkg, cert)',
    'val title = "Choose an item (login)"',
    '// The old code called client.item(vault, name) here.',
    '/* totpNow(secret) used to run here */',
    'private fun showItem(entry: ManualItemEntry) {',
    'fun item(vault: String, name: String): ItemDetail',
    'LoginIndex.totps(client)',
    'val status = client.autofillCopyField(entry.vault, entry.name, choice.id, target, null)',
    'client.copySecret(SecretCopyKind.TOTP_CODE, code)',
    'fun putRichItem(vault: String, input: RichItemInput): ItemDetail',
  ]) {
    assert.deepEqual(findings(release), [], release)
  }
})
