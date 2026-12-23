## Decisions

### D1 The gateway moves the bytes, the extension decides
Archives are megabytes to gigabytes and arrive hundreds at a time. WebAssembly calls have small memory and CPU budgets, and an actor runs writes one after another. So the gateway streams, and the extension sees one small text per package. Reads never reach it: a client asks for hundreds of descriptions before each build.

### D2 No new interface
A document is checked by an ordinary `read` tool, called with the caller's rights cut down to `read`. It can run beside other calls and cannot change anything, and the extension interface stays at its version.

### D3 Descriptions are objects in the bucket, not rows
Many small commits to one actor stall the storage engine, and descriptions are only ever looked up by name.

### D4 Nothing can be replaced
An object's address has its digest. A document is stored only if there is none at its address. So a stolen token can add packages but not change ones that people already use.

### D5 The forge measures
A description's hash and size are compared with what the gateway measured while the archive arrived, unpacked. Memory and size limits apply before anything is stored. The facts are stored before the object, so an object that can be read always has them.

### D6 One key per installation, behind a trait
`Signer` has two calls, `public_key` and `sign`, so the key can live in a cloud key service that never gives it out. The forge's own keys are for development. A deployed forge has no signer until a key service is configured. Nix signs the whole reference list, up to 14 KB in nixpkgs, so the service's message limit has to be tested first.

### D7 Redirects
Downloads of objects are 307 redirects to links into the bucket. A miss is a 307 to `cache.nixos.org`, so a push skips what is public already.

## Risks

- A pushed package may not be what its source builds. Access to push is the only protection, so builds of pull requests must not have it.
- The gateway remembers for ten seconds whether a repository is private and what it has installed.
- The cache only grows until clean-up is built.
