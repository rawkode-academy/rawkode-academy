## 1. Host capabilities

- [x] 1.1 WIT: `deploy-key`, `make-deploy-key` and `push` in `git`, `git.pushed` event
- [x] 1.2 Manifest `egress: from`; work out the allow list from the applied configuration on every push
- [x] 1.3 Refuse private addresses unless `forge.cue` lists the host; connect to the checked address
- [x] 1.4 Host keys: GitHub, GitLab, Bitbucket and Codeberg built in; `host_key` from settings
- [x] 1.5 Move the engine in `mirror.rs` behind the import, with plain, force-with-lease and force pushes; the caller gives the leases
- [x] 1.6 Keys per installation; take over core keys once; delete on uninstall
- [x] 1.7 Tests: egress follows configuration, private addresses, host keys, all three push modes, one refused branch

## 2. Mirrors extension

- [x] 2.1 Settings schema and validation
- [x] 2.2 Push on updates and every 10 minutes; keep the confirmed sha of each ref for leases
- [x] 2.3 Settings card and `status` tool
- [x] 2.4 End-to-end test for all three modes; publish 0.1.0

## 3. Switch over

- [x] 3.1 Monorepo `tartan.cue`: install Mirrors in place of `mirrors:` with `push: "force-with-lease"`; check the deploy key is unchanged
- [x] 3.2 Remove core mirrors: config key, table, worker, route and Settings section
- [x] 3.3 Remove the key takeover

## 4. Docs

- [x] 4.1 Mirrors, Configuration, Deploying and Extensions pages
