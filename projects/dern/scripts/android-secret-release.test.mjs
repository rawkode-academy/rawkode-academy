// The Android autofill, process-text and credential classes never read a
// secret themselves: Rust releases it to the target it fits, or after a
// recorded confirmation (`autofill_fill`, `autofill_fill_field`,
// `totp_code`, `CallerInfo`; design-core WP-C5, S13). This fails when a
// class under an `autofill` or `credential` package reads an item
// (`item(`) or computes a one-time code from its secret (`totpNow(` /
// `totp_now(`). It runs in the android task.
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

// The calls that read a secret outside Rust's release rules.
const forbidden = [
  { what: 'an item read (call autofillFill, autofillFillField or autofillFields)', pattern: /(?<!\bfun\s+`?)\bitem\s*\(/ },
  { what: 'a one-time code from the secret (call totpCode or autofillFill)', pattern: /(?<!\bfun\s+`?)\b(?:totpNow|totp_now)\s*\(/ },
]

// `text` with comments and the contents of string literals blanked, so a
// label such as "Choose an item (login)" or a comment naming the old call
// is not a finding. Line breaks are kept for the line numbers.
export const code = text =>
  text
    .replace(/\/\*[\s\S]*?\*\//g, comment => comment.replace(/[^\n]/g, ' '))
    .replace(/"""[\s\S]*?"""/g, literal => literal.replace(/[^\n]/g, ' '))
    .replace(/"(?:\\.|[^"\\\n])*"/g, literal => '"' + ' '.repeat(literal.length - 2) + '"')
    .replace(/\/\/[^\n]*/g, comment => ' '.repeat(comment.length))

// Every forbidden call in `text`, with its line number.
export const findings = text =>
  code(text)
    .split('\n')
    .flatMap((line, index) =>
      forbidden
        .filter(({ pattern }) => pattern.test(line))
        .map(({ what }) => `${index + 1}: ${what}: ${line.trim()}`))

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
  ]) {
    assert.deepEqual(findings(release), [], release)
  }
})
