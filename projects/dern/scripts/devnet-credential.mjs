// Test-only substitute for the USB adapter in scripts/devnet.sh. All state
// lives beside this temporary copy in a private directory for one devnet.
import { createHash, createHmac, generateKeyPairSync, randomBytes, sign } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'

const [rp, challenge, salt, action] = process.argv.slice(-4)
const file = new URL('./' + Buffer.from(salt, 'base64url').toString('hex'), import.meta.url)
const hash = (data) => createHash('sha256').update(data).digest()
const decode = (data) => Buffer.from(data, 'base64url')
if (action === 'create') {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  writeFileSync(file, JSON.stringify({
    jwk: privateKey.export({ format: 'jwk' }),
    seed: randomBytes(32).toString('base64url'),
  }), { flag: 'wx', mode: 0o600 })
}
const { jwk, seed } = JSON.parse(readFileSync(file))
const cose = Buffer.concat([
  Buffer.from('a5010203262001215820', 'hex'), decode(jwk.x),
  Buffer.from('225820', 'hex'), decode(jwk.y),
])
const client = Buffer.from(JSON.stringify({
  type: 'webauthn.get', origin: 'https://' + rp, crossOrigin: false, challenge,
}))
const data = Buffer.concat([hash(rp), Buffer.from([5, 0, 0, 0, 0])])
const signature = sign('sha256', Buffer.concat([data, hash(client)]), { key: jwk, format: 'jwk' })
const fields = [hash(cose), cose, data, signature, client]
process.stdout.write(createHmac('sha256', decode(seed)).update(decode(salt)).digest())
process.stdout.write(JSON.stringify(fields.map((v) => v.toString('base64url'))))
