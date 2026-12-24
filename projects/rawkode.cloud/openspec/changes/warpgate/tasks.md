## 1. Before anything goes live

- [ ] 1.1 Release the bundle that already waits on `main`, with the certificate fix
- [x] 1.2 On a cluster on one machine, with Cilium's Gateway: the encrypted hop to Warpgate, WebSockets through both, and the visitor's address in the log
- [x] 1.3 Litestream against an S3 stand-in: kill the pod, wrong key, no network, empty bucket, back to an earlier moment
- [ ] 1.6 The same restart against R2, right after the release
- [x] 1.4 Check that Academy sends a `preferred_username` for everybody who may sign in, because Warpgate needs it for a new account
- [x] 1.5 Check how long a session lasts, and set it to a working day at most

## 2. Infrastructure

- [x] 2.1 The private bucket and a token for it alone
- [x] 2.2 The Infisical folder, its secrets, and the cluster's right to read it
- [x] 2.3 DNS for `rawkode.cloud` and `hubble.rawkode.cloud`, on both nodes and without Cloudflare's proxy
- [x] 2.4 David applies it (step 1)

## 3. Academy

- [x] 3.1 The callback `https://rawkode.cloud/@warpgate/api/sso/return` in the client and in a new migration, with its tests
- [x] 3.2 The roles `admin` and `operator` for Warpgate
- [x] 3.3 Remove the Teleport client `rawkode-cloud`, once nothing uses it
- [ ] 3.4 David adds the secret and gives himself the role (steps 2 and 3)

## 4. Cluster

- [x] 4.1 `gitops/config/warpgate`: the StatefulSet with restore, apply and copy, its configuration, and the apps and roles
- [x] 4.2 The namespace in the secret store's list, and the ExternalSecret
- [x] 4.3 Listeners, routes, both certificates and the `BackendTLSPolicy`
- [x] 4.4 Network policies: in only from the Gateway, out only to Academy, R2, DNS and Hubble
- [x] 4.5 Replace the workflow's Warpgate check with one that validates the new configuration and the apps
- [ ] 4.6 Publish the bundle, and David releases it (step 4)

## 5. Check and finish

- [ ] 5.1 David signs in and opens Hubble (step 5)
- [ ] 5.2 Try every scenario of both specifications, with a second account for `operator` and for no role
- [ ] 5.3 Turn passwords off, and try the way back with `kubectl`
- [ ] 5.4 Delete the pod and compare accounts and log
- [x] 5.5 Remove `projects/rawkode.cloud/warpgate`
- [x] 5.6 README: Warpgate in the table, how to add an app, how to restore, how to sign in without Academy
- [ ] 5.7 Close issue 3
