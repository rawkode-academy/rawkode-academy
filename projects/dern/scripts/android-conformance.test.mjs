// The Android conformance map (docs/android-conformance.md, Android design
// A24) stays complete and true: every client conformance row, every row of
// the mobile API checklist and every Flutter Android audit commit has a row,
// every row names a test or a device check, every named test exists, and
// every test of the conformance suites is mapped by some row.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, existsSync } from 'node:fs'
import { join, sep } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const map = readFileSync(join(root, 'docs/android-conformance.md'), 'utf8')
const conformance = readFileSync(join(root, 'docs/client-conformance.md'), 'utf8')

const clientRows = Array.from({ length: 28 }, (_, index) => `S${index + 1}`)
const checklistRows = Array.from({ length: 15 }, (_, index) => `M${index + 1}`)
const auditCommits = [
  '4f051183e', 'e144a1d41', '95f509902', 'bff0cf192', 'c700f25af', 'e977f9858',
  'c59ea30bc', '7eb80424b', 'a8c68194e', 'c3c843d72', 'f7541c06e', 'f42ecd445',
  '6103ec9c7', '4e29afe42', 'dd521efcd', '408c8e1cb', '1c1127cca', 'd461949cf',
  '8c395bb50', '7cd20eb05', '20db3237c', 'dae351832', '9d4438e1e', '3b5c8d368',
  'b36c8f931', '7ab8b0a9a', '73cf3d107', 'b269ec505', '578336b1b', '0dc2ef5a8',
  '3c8cb11d9', '901ec8717',
]

// The map's table rows, by their first cell.
const rows = new Map()
for (const line of map.split('\n')) {
  const cells = line.split('|').map(cell => cell.trim())
  if (cells.length < 4 || !/^(S\d+|M\d+|[0-9a-f]{9})$/.test(cells[1])) continue
  assert.ok(!rows.has(cells[1]), `${cells[1]} has two rows`)
  rows.set(cells[1], cells.at(-2))
}

// Every Kotlin source under apps/android, skipping build output.
const android = join(root, 'apps/android')
const kotlin = readdirSync(android, { recursive: true })
  .filter(path => path.endsWith('.kt'))
  .filter(path => !path.split(sep).includes('build'))
const kotlinClass = name => {
  const files = kotlin.filter(path => path.endsWith(`${sep}${name}.kt`))
  assert.equal(files.length, 1, `${name}.kt is one file under apps/android`)
  return readFileSync(join(android, files[0]), 'utf8')
}

// What a row names: Kotlin tests (`Class.method`), Rust tests
// (`crates/<path>::name`) and device checks (**A<n>**).
const references = cell => ({
  kotlin: [...cell.matchAll(/`([A-Z][A-Za-z]+Test)\.([a-z][A-Za-z]+)`/g)].map(([, name, method]) => ({ name, method })),
  rust: [...cell.matchAll(/`(crates\/[^`:]+\.rs)::([a-z_]+)`/g)].map(([, path, name]) => ({ path, name })),
  device: [...cell.matchAll(/\*\*(A\d+)\*\*/g)].map(([, id]) => id),
})

test('every row, checklist item and audit commit is mapped', () => {
  for (const id of [...clientRows, ...checklistRows, ...auditCommits]) {
    assert.ok(rows.has(id), `${id} has no row in docs/android-conformance.md`)
    const { kotlin: kotlinTests, rust, device } = references(rows.get(id))
    assert.ok(kotlinTests.length + rust.length + device.length > 0, `${id} names no test or device check`)
  }
})

test('every client row names a SecurityConformanceTest test', () => {
  for (const id of clientRows) {
    const named = references(rows.get(id)).kotlin.map(({ name }) => name)
    assert.ok(named.includes('SecurityConformanceTest'), `${id} names no SecurityConformanceTest test`)
  }
})

test('every named test exists', () => {
  for (const [id, cell] of rows) {
    const { kotlin: kotlinTests, rust } = references(cell)
    for (const { name, method } of kotlinTests) {
      assert.ok(new RegExp(`fun ${method}\\(`).test(kotlinClass(name)), `${id}: ${name}.${method} does not exist`)
    }
    for (const { path, name } of rust) {
      const file = join(root, path)
      assert.ok(existsSync(file), `${id}: ${path} does not exist`)
      assert.ok(new RegExp(`fn ${name}\\(`).test(readFileSync(file, 'utf8')), `${id}: ${path}::${name} does not exist`)
    }
  }
})

test('every device check is on the Android device checklist', () => {
  const checklist = conformance.slice(conformance.indexOf('### Android device'), conformance.indexOf('### iOS device'))
  for (const [id, cell] of rows) {
    for (const check of references(cell).device) {
      assert.ok(checklist.includes(`**${check}**`), `${id}: device check ${check} is not on the checklist`)
    }
  }
})

test('every conformance suite test is mapped', () => {
  const mapped = new Set([...rows.values()].flatMap(cell => references(cell).kotlin.map(({ name, method }) => `${name}.${method}`)))
  for (const suite of ['SecurityConformanceTest', 'DeviceSecurityTest']) {
    const tests = [...kotlinClass(suite).matchAll(/@Test\s+fun ([a-zA-Z]+)\(/g)].map(([, method]) => method)
    assert.ok(tests.length > 0, `${suite} has no tests`)
    for (const method of tests) {
      assert.ok(mapped.has(`${suite}.${method}`), `${suite}.${method} is mapped by no row`)
    }
  }
})

test('the Android column of client-conformance.md is Done and names its SecurityConformanceTest', () => {
  const evidence = conformance.slice(conformance.indexOf('## Evidence per client'), conformance.indexOf('## Feature parity'))
  for (const id of clientRows) {
    const line = evidence.split('\n').find(row => row.startsWith(`| ${id} |`))
    assert.ok(line, `${id} has no evidence row in docs/client-conformance.md`)
    const cell = line.split(' | ')[1]
    assert.match(cell, /^Done \(\[map\]\(android-conformance\.md\)\)\. `android`: /, `${id}: the Android cell is not Done with its CI job`)
    const suite = references(rows.get(id)).kotlin.find(({ name }) => name === 'SecurityConformanceTest')
    assert.ok(cell.includes(`\`SecurityConformanceTest.${suite.method}\``), `${id}: the Android cell does not name SecurityConformanceTest.${suite.method}`)
    for (const check of references(rows.get(id)).device) {
      assert.ok(cell.includes(`**${check}**`), `${id}: the Android cell does not name device check ${check}`)
    }
  }
})
