## 1. Configuration

- [x] 1.1 `access` in `tartan-config`: roles, groups, users, permissions and what a change to it does
- [x] 1.2 Store it with the applied configuration; refuse unknown extension permissions
- [x] 1.3 Refuse to land a change to it without `access.change`

## 2. The forge

- [x] 2.1 Work out a person's rights per repository, for the API, Git, images and MCP
- [x] 2.2 Hide private repositories from people they don't name
- [x] 2.3 Branch, tag and `main` rules for pushes; mirrored branches need `builds.trusted`
- [x] 2.4 Untrusted CI for branches pushed without `builds.trusted`

## 3. Extensions

- [x] 3.1 `access` and `allow` in manifests; the `write` fallback
- [x] 3.2 Pull requests, Issues, Releases, Mirrors and Cuenv Build declare theirs

## 4. Web

- [x] 4.1 The line to send an owner, in Settings
- [x] 4.2 Who gets or loses what, on a pull request

## 5. Docs and checks

- [x] 5.1 Repository access page, and the pages that spoke of owners only
- [x] 5.2 End-to-end test with contributors; run `scripts/e2e.sh`
- [ ] 5.3 Publish the extensions' new versions
