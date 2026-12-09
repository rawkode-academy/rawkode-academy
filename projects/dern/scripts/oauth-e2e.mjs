#!/usr/bin/env node
// OAuth sign-in against the devnet: `dern init` and `dern login` for an
// account that has no password session, approved in a headless browser.
// Checks that a refused approval fails cleanly and that later commands
// refresh the token without a browser.
//
// Usage: node scripts/oauth-e2e.mjs devnet/devnet.json [path/to/dern]
// (default: DERN_BIN, else target/debug/dern)
// Needs `npm install` in devnet/ (Playwright) and
// `npx playwright install chromium`, or DERN_CHROMIUM pointing at a browser.
import { spawn } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const require = createRequire(resolve('devnet/package.json'))
const { chromium } = require('playwright')

const [devnetPath, bin = process.env.DERN_BIN ?? resolve('target/debug/dern')] = process.argv.slice(2)
if (!devnetPath) throw new Error('usage: oauth-e2e.mjs devnet.json [dern]')
const devnet = JSON.parse(readFileSync(devnetPath, 'utf8'))
const dave = devnet.accounts.dave
const work = mkdtempSync(join(tmpdir(), 'dern-oauth-'))
const env = {
  ...process.env,
  DERN_HOME: join(work, 'home'),
  DERN_HANDLE: dave.handle,
  DERN_PDS: dave.pds,
  DERN_PLC: devnet.plc,
  DERN_PASSPHRASE: 'correct horse battery staple',
  DERN_NO_BROWSER: '1',
}
delete env.DERN_PASSWORD

const browser = await chromium.launch(
  process.env.DERN_CHROMIUM ? { executablePath: process.env.DERN_CHROMIUM } : {},
)

function step(s) {
  console.log(`\n\x1b[1m== ${s}\x1b[0m`)
}

// Approves (or denies) Dern on the PDS's consent screen.
async function consent(url, approve) {
  const page = await browser.newPage()
  try {
    await page.goto(url)
    const password = page.locator('input[type=password]')
    await password.waitFor({ timeout: 15000 })
    const identifier = page.locator('input[type=text]').first()
    if ((await identifier.count()) && !(await identifier.inputValue())) {
      await identifier.fill(dave.handle)
    }
    await password.fill(dave.password)
    await page.locator('button[type=submit]').first().click()
    const button = page.getByRole('button', { name: approve ? /^authorize$/i : /deny/i })
    await button.waitFor({ timeout: 15000 })
    const text = await page.innerText('body')
    for (const want of ['academy.rawkode.dern.vault']) {
      if (!text.includes(want)) throw new Error(`consent screen does not mention ${want}`)
    }
    await button.click()
    // The authorize URL itself mentions 127.0.0.1, so match the host.
    await page.waitForURL((u) => u.hostname === '127.0.0.1', { timeout: 15000 })
  } finally {
    await page.close()
  }
}

const PTY_HELPER = `
import fcntl, os, pty, select, sys, termios
master, slave = pty.openpty()
pid = os.fork()
if pid == 0:
    os.close(master)
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.close(slave)
    os.execvp(sys.argv[1], sys.argv[1:])
os.close(slave)
buf = b""
approved = False
while True:
    r, _, _ = select.select([master], [], [], 0.05)
    if master in r:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            chunk = b""
        if chunk:
            os.write(2, chunk)
            buf += chunk
            if not approved and b"Approve? [y/N]" in buf:
                os.write(master, b"y\\n")
                approved = True
    wpid, status = os.waitpid(pid, os.WNOHANG)
    if wpid == pid:
        while True:
            r2, _, _ = select.select([master], [], [], 0)
            if not r2:
                break
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            os.write(2, chunk)
        os.close(master)
        code = os.waitstatus_to_exitcode(status)
        sys.exit(code if code >= 0 else 128 - code)
`

// Runs dern; approves the first sign-in link it prints and answers the
// recovery kit confirmation. When ttyApprove is set, wraps execution in a PTY
// so /dev/tty SAS confirmation succeeds without reading from stdin.
function dern(
  args,
  { approve = true, input, home, onOutput, ttyApprove = false, omitHandle = false } = {},
) {
  return new Promise((resolve, reject) => {
    const cmd = ttyApprove ? 'python3' : bin
    const cmdArgs = ttyApprove ? ['-c', PTY_HELPER, bin, ...args] : args
    const childEnv = { ...env }
    if (home) childEnv.DERN_HOME = join(work, home)
    if (omitHandle) delete childEnv.DERN_HANDLE
    const child = spawn(cmd, cmdArgs, { env: childEnv })
    let out = ''
    let linked = false
    let kit = false
    const seen = (chunk) => {
      process.stdout.write(chunk)
      out += chunk
      onOutput?.(out)
      const link = out.match(/(https?:\/\/\S+\/oauth\/authorize\?\S+)/)
      if (link && !linked) {
        linked = true
        consent(link[1], approve).catch((e) => {
          console.error(`consent failed: ${e.message}`)
          child.kill()
          reject(e)
        })
      }
      const k = out.match(/DERN-[0-9a-f-]+/)
      if (k && !kit) {
        kit = true
        child.stdin.write(`${k[0].split('-').pop()}\n`)
      }
    }
    child.stdout.on('data', seen)
    child.stderr.on('data', seen)
    if (input !== undefined) child.stdin.end(input)
    child.on('exit', (code, signal) => resolve({ code: code ?? signal, out }))
  })
}

async function ok(args, opts) {
  const r = await dern(args, opts)
  if (r.code !== 0) throw new Error(`dern ${args.join(' ')} exited ${r.code}`)
  return r.out
}

try {
  step('a refused approval fails cleanly')
  const denied = await dern(['init', '--device-name', 'laptop', '--dir', join(work, 'cfg')], {
    approve: false,
  })
  if (denied.code === 0 || !/refused|access_denied/i.test(denied.out)) {
    throw new Error(`init did not report the refusal (exit ${denied.code}): ${denied.out.slice(-300)}`)
  }

  step('init with OAuth')
  await ok(['init', '--device-name', 'laptop', '--dir', join(work, 'cfg'), '--core-types', 'Secret'])

  step('later commands refresh the session without a browser')
  await ok(['item', 'set', 'Personal', 'api', '-t', '#Secret', '-f', 'value=-'], {
    input: 's3cret\n',
  })
  for (let i = 0; i < 2; i++) {
    const got = await ok(['item', 'get', 'Personal', 'api', '--field', 'value'])
    if (!got.includes('s3cret')) throw new Error('item did not round-trip')
  }

  step('dern login signs in again')
  await ok(['login'])
  await ok(['vault', 'list'])

  step('a second device pairs through the PDS with OAuth tokens')
  let shown
  const ticket = new Promise((res) => {
    shown = res
  })
  const joining = ok(['device', 'join', '--name', 'phone'], {
    home: 'phone',
    ttyApprove: true,
    onOutput: (out) => {
      const t = out.match(/dernpair:[A-Za-z0-9_-]+/)
      if (t) shown(t[0])
    },
  })
  await ok(['device', 'add', '-'], { input: `${await ticket}\n`, ttyApprove: true })
  await joining
  const read = await ok(['item', 'get', 'Personal', 'api', '--field', 'value'], { home: 'phone' })
  if (!read.includes('s3cret')) throw new Error('the paired device cannot read')

  step('PDS purge with OAuth tokens and fresh OAuth re-init')
  const dryRun = await ok(['account', 'purge-pds', '--dry-run'], { omitHandle: true })
  if (!dryRun.includes(dave.did)) {
    throw new Error(`purge-pds --dry-run did not mention ${dave.did}: ${dryRun}`)
  }
  if (!/Owned vault spaces:\s+[1-9]/.test(dryRun)) {
    throw new Error(`purge-pds --dry-run did not report owned vault spaces: ${dryRun}`)
  }
  await ok(['account', 'purge-pds', '--confirm', dave.did], { omitHandle: true })
  if (existsSync(join(work, 'home', 'keyring.json'))) {
    throw new Error('purge-pds did not wipe local keyring.json')
  }
  const afterPurge = await ok(['account', 'purge-pds', '--dry-run'])
  if (
    !afterPurge.includes(dave.did) ||
    !/Public records:\s+0\b/.test(afterPurge) ||
    !/Owned vault spaces:\s+0\b/.test(afterPurge) ||
    !/Pairing spaces:\s+0\b/.test(afterPurge)
  ) {
    throw new Error(`PDS was not empty after purge-pds: ${afterPurge}`)
  }
  await ok([
    'init',
    '--device-name',
    'laptop-reset',
    '--dir',
    join(work, 'cfg-reset'),
    '--core-types',
    'Secret',
  ])
  await ok(['item', 'set', 'Personal', 'api-reset', '-t', '#Secret', '-f', 'value=-'], {
    input: 'fresh-s3cret\n',
  })
  const gotReset = await ok(['item', 'get', 'Personal', 'api-reset', '--field', 'value'])
  if (!gotReset.includes('fresh-s3cret')) throw new Error('re-initialized vault did not round-trip')

  console.log('\n\x1b[1m== all good\x1b[0m')
} finally {
  await browser.close()
}
