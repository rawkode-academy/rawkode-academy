// Local atproto network for Dern integration tests: a PLC directory and two
// PDSes with spaces enabled, plus test accounts on them. Writes connection
// details to devnet.json and keeps running until killed.
import { writeFileSync } from 'node:fs'
import { TestNetworkNoAppView } from '@atproto/dev-env'

const net = await TestNetworkNoAppView.create({ extraPdses: 1 })

async function createAccount(pds, handle, password) {
  const url = `http://localhost:${pds.port}`
  const res = await fetch(`${url}/xrpc/com.atproto.server.createAccount`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ handle, email: `${handle}@example.com`, password }),
  })
  if (!res.ok) throw new Error(`createAccount ${handle}: ${await res.text()}`)
  const body = await res.json()
  return { handle, did: body.did, password, pds: url }
}

const pdsA = net.pds
const pdsB = net.extraPdses[0]
const alice = await createAccount(pdsA, 'alice.test', 'alice-pass')
const bob = await createAccount(pdsB, 'bob.test2', 'bob-pass')
const carol = await createAccount(pdsA, 'carol.test', 'carol-pass')
// Signs in only with OAuth (scripts/oauth-e2e.mjs).
const dave = await createAccount(pdsB, 'dave.test2', 'dave-pass')

const info = {
  plc: net.plc.url,
  accounts: { alice, bob, carol, dave },
}
writeFileSync(new URL('./devnet.json', import.meta.url), JSON.stringify(info, null, 2))
console.log('DEVNET READY', JSON.stringify(info))

process.on('SIGTERM', async () => {
  await net.close()
  process.exit(0)
})
setInterval(() => {}, 1 << 30)
