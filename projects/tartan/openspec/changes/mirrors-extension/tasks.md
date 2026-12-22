## 1. Host capabilities

- [ ] 1.1 WIT: `secrets` (public key, make, forget), `git` (refs), `git-push` effect, `git.pushed` event
- [ ] 1.2 Manifest `egress: from`; work out the allow list when a configuration is applied and check it on every push
- [ ] 1.3 Refuse private addresses unless `forge.cue` lists the host; connect to the checked address
- [ ] 1.4 Host keys: GitHub, GitLab, Bitbucket and Codeberg built in; `host_key` from settings
- [ ] 1.5 Move the engine in `mirror.rs` behind the effect, with plain and force pushes; remove leases
- [ ] 1.6 Keys per installation; take over core keys once; delete on uninstall
- [ ] 1.7 Tests: egress follows configuration, private addresses, host keys, both push modes, one refused branch

## 2. Mirrors extension

- [ ] 2.1 Settings schema and validation
- [ ] 2.2 Push on updates and every 10 minutes
- [ ] 2.3 Settings card and `status` tool
- [ ] 2.4 End-to-end test for both modes; publish 0.1.0

## 3. Switch over

- [ ] 3.1 Monorepo `tartan.cue`: install Mirrors in place of `mirrors:`; check the deploy key is unchanged
- [ ] 3.2 Remove core mirrors: config key, table, worker, route and Settings section
- [ ] 3.3 Remove the key takeover

## 4. Docs

- [ ] 4.1 Configuration, Deploying and Extensions pages
