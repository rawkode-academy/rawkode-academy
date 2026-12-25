## 1. Files for extensions

- [x] 1.1 Manifest `files`, checked when a package is read
- [x] 1.2 Uploads: stream, hash packed and unpacked, limits, nothing stored on failure
- [x] 1.3 Documents: check with the extension's tool, sign, first one stays
- [x] 1.4 Downloads: rights, links into the bucket, fallback
- [x] 1.5 `Signer`, with keys the forge keeps for development

## 2. Nix cache extension

- [x] 2.1 Check and rewrite `.narinfo`, Nix's fingerprint
- [x] 2.2 Test with the Nix client: push, fetch, signatures, a private repository

## 3. Signing in a deployment

- [x] 3.1a Exercise the KMS protocol and verify 16 KiB and 64 KiB Ed25519 signatures against a local service
- [ ] 3.1b Run `kms_probe` against a provisioned Google Cloud KMS test key and verify a 16 KiB message
- [x] 3.2 `Signer` on it, with the forge's service account, and its block in `forge.cue`

## 4. Use

- [x] 4.1 Push from builds of listed branches only, with the job's token
- [ ] 4.4 Push from the monorepo's builds on main
- [ ] 4.2 A size limit per repository: the oldest first, never what a kept package needs
- [ ] 4.3 Page with the address, the key and what is stored

## 5. Docs

- [x] 5.1 Nix cache, Extensions and Access pages
