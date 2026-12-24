## ADDED Requirements

### Requirement: Extensions declare the files they keep
A manifest's `files` SHALL name a prefix and the addresses below it. The forge SHALL serve them at `/-/<prefix>/<repository>/…` for repositories that have the extension installed, and SHALL refuse a package whose declaration it cannot serve.

#### Scenario: Not installed
- **WHEN** a client asks for a file of a repository without the extension
- **THEN** it gets 404

### Requirement: Objects are what their address says
The forge SHALL store an object only if its SHA-256 is the one in its address, it unpacks, and it is within the declared sizes, packed and unpacked. Otherwise it SHALL store nothing.

#### Scenario: Other content
- **WHEN** a client stores bytes whose digest is not the one in the address
- **THEN** it gets 400 and nothing is stored

#### Scenario: Small file that unpacks to a huge one
- **WHEN** an archive unpacks to more than `max_unpacked_bytes`
- **THEN** it gets 413 and nothing is stored

### Requirement: Documents are checked and never replaced
The forge SHALL store a document only after the object it names, and as the extension's tool wrote it from the document and the object's measured facts. A document at an address that has one SHALL change nothing.

#### Scenario: Second push
- **WHEN** a client stores a valid document at an address that has one
- **THEN** it gets 200 and the first document is still served

#### Scenario: Refused by the tool
- **WHEN** the tool answers `invalid`
- **THEN** the client gets 400 with the tool's message

### Requirement: Private keys stay in the key service
The forge SHALL sign with an Ed25519 key of the installation's own and SHALL give out only its public half. A deployed forge without a key service SHALL refuse documents that need a signature.

#### Scenario: Repository moved
- **WHEN** a repository with a key moves
- **THEN** its key and the key's name stay the same

### Requirement: Files follow the repository's access
Reading SHALL take what browsing the repository takes. Storing SHALL take `branches.push`, `tags.push` or a permission the declaration's `allow` names.

A build SHALL be able to read its repository's files with an identity token whose audience is the address of those files, and to store files only if the setting the declaration's `builds` names lists its branch.

#### Scenario: Build of another branch
- **WHEN** a build of a branch that isn't listed stores a file
- **THEN** it gets 403

#### Scenario: Token for something else
- **WHEN** a build's token is for another audience or another repository
- **THEN** it counts as no credential

#### Scenario: Private repository
- **WHEN** a client without a credential asks for a private repository's file
- **THEN** it gets 401 with a Basic challenge

### Requirement: Downloads don't run the extension
The forge SHALL answer reads without calling the extension. It SHALL redirect a download of an object to a link into the bucket that expires within five minutes, and a missing object or document to `fallback` if there is one.

#### Scenario: Missing document
- **WHEN** a client asks for a document that is not here and `fallback` is `https://cache.nixos.org`
- **THEN** it is redirected to the same address there with 307
