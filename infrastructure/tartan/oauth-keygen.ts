// Prints a fresh ES256 private JWKS, as `tt admin oauth keygen` does, for the
// forge's TARTAN_OAUTH_KEYS. infrastructure.cue runs it as a write-only secret,
// so the key goes to Infisical and never into state.
const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"]);
const { kty, crv, x, y, d } = await crypto.subtle.exportKey("jwk", pair.privateKey);
const kid = Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString("hex");
process.stdout.write(JSON.stringify({ keys: [{ kty, crv, alg: "ES256", use: "sig", kid, x, y, d }] }));
