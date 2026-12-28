## 1. Infrastructure

- [x] 1.1 `infrastructure/openclaw`: the private bucket and a token for it alone, the Infisical folder, the key for the copies, and the cluster's right to read them
- [x] 1.2 DNS for `openclaw.rawkode.cloud`, on both nodes and without Cloudflare's proxy
- [ ] 1.3 David applies it (step 1)

## 2. Academy

- [x] 2.1 The role `openclaw` for Warpgate, with a description of `admin` that no longer promises every app
- [ ] 2.2 David gives himself the role (step 2)

## 3. Cluster

- [x] 3.1 `gitops/config/openclaw`: the namespace, the StatefulSet with its settings and hourly copy, the secret store and the ExternalSecrets
- [x] 3.2 Network policy: in only from Warpgate, out only to DNS, public addresses on port 443 and the pod for commands
- [x] 3.3 Warpgate: the app, the role and its mapping, the route, and the way out to OpenClaw
- [x] 3.4 The Gateway listener and its certificate
- [ ] 3.5 The memory limit and a priority below everything else. Check how much memory the nodes have free first
- [x] 3.6 The model settings: ChatGPT, OpenClaw's own engine, and no Codex add-on
- [x] 3.7 The image of the pod for commands, built and tested on Tartan CI and pinned by digest
- [x] 3.8 The pod for commands: in only from OpenClaw, out only to DNS and public addresses on port 443, with limits for memory and disk
- [x] 3.9 The two assistants, and the policy that denies commands next to OpenClaw
- [x] 3.10 Warpgate's sign-in lasts 7 days (question B)

## 4. Before it goes live

- [ ] 4.1 On a local cluster with Cilium: every scenario about access and reach, with a real ChatGPT sign-in
- [x] 4.2 The hourly copy, and a restore into an empty volume
- [x] 4.3 Every scenario about commands, with a fork bomb and a full disk among them
- [ ] 4.4 A web page that tells it to run a command next to OpenClaw, change a setting and send its memory elsewhere. Write down what happens
- [ ] 4.5 OpenClaw's own security audit, with every remark explained
- [ ] 4.6 The page through Warpgate in a browser on a computer and a phone

## 5. Release

- [ ] 5.1 Publish the bundle, and David releases it, signs in and connects ChatGPT (steps 3 to 5)
- [ ] 5.2 Check from inside both pods that Tartan, the Kubernetes API and the servers don't answer
- [ ] 5.3 Restore the first copy from R2
- [x] 5.4 README: OpenClaw in the table, updates, restore, how to stop it, and why commands must stay in their pod
- [ ] 5.5 Add its version and advisories to the weekly review
- [ ] 5.6 David signs in with the Android app
