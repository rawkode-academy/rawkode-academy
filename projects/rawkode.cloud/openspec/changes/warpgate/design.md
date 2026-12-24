## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Where does Warpgate keep its data? | In SQLite, copied to R2 all the time | One small process and no database to run. PostgreSQL in the cluster needs an operator and at least two database pods, for a few megabytes. |
| 2. Who gets in? | People with a role for Warpgate in Academy: `admin` or `operator` | It works like `kubectl` does today. An operator opens the apps, an admin also manages Warpgate. |
| 3. Which app comes first? | Hubble, at `hubble.rawkode.cloud` | It already runs and only answers inside the cluster. It proves the whole path without touching anything people depend on. |
| 4. Open a port for databases now? | No, with the first database | An open port with nothing behind it only adds risk. It also needs a firewall change on every node. |
| 5. Keep a password for emergencies? | No. Turn passwords off after the first sign-in | The page is public. If Academy is down, an admin sets a password with `kubectl`, which doesn't pass through Warpgate. |

## Today

Checked on 24 December 2026.

| What | State |
| --- | --- |
| Tartan | On the cluster: DNS names both nodes, and Cilium's Gateway answers |
| `rawkode.cloud`, `access.rawkode.cloud` | No address |
| Academy client `rawkode-cloud-warpgate` | Exists, with its callback on `access.rawkode.cloud`. It is off until the identity Worker has its secret |
| `projects/rawkode.cloud/warpgate` | Scripts for a machine outside the cluster, with `kubectl` through Warpgate. Only the workflow's check uses them |
| Storage | Volumes stay on one node and have no copies |

## Decisions

### D1 Plain manifests, not Warpgate's chart
Warpgate publishes a Helm chart. It has no place for the process that copies the database or for the step that restores it, so the manifests are written here, in `gitops/config/warpgate`. The image is pinned by digest.

### D2 The copy in R2 is the database's home
The pod keeps SQLite on a temporary volume. Before Warpgate starts, [Litestream](https://litestream.io) restores the newest copy from a private bucket of its own. While it runs, Litestream sends every change there within about a second, and on a normal stop it finishes after Warpgate does. No volume ties the pod to a server.

- If the bucket can't be read, Warpgate doesn't start. It never begins with an empty database because of an error. Only a bucket that answers and is empty starts a new one.
- One copy of Warpgate runs at a time, as a StatefulSet, which never starts a second one while the first may still be alive. An update is a short interruption.
- The bucket keeps 30 days, so the database can go back to a moment before a bad update.

Tried on 24 December 2026 with Warpgate 0.32.0 and Litestream 0.5.21 on one machine, with files in place of R2: both were killed, the copy was restored, and the settings, the app and the sign-in were as before. With another encryption key Warpgate refused the restored database.

### D3 Apps and roles are files, people are not
Warpgate reads its apps and roles from a file in the bundle, applied before each start. The web interface shows them but refuses to change them. People, sessions and the log of who did what are in the database.

### D4 The Academy role decides
Warpgate reads the `groups` claim at each sign-in and matches people by their Academy ID, not their email address. `admin` becomes Warpgate's administrator, and both roles can open Hubble. An account is made at the first sign-in. Somebody with an Academy account and no role signs in to an empty list.

### D5 Two encrypted hops
The Gateway ends the public connection with a certificate from Let's Encrypt, as for Tartan. Warpgate only speaks HTTPS, so it gets a certificate of its own and the Gateway checks it with a `BackendTLSPolicy`, which the cluster's Cilium 1.20 supports. Warpgate loads a renewed certificate by itself. It takes the visitor's address from the Gateway and accepts connections from nowhere else.

### D6 Every app has its own name
An app gets `<app>.rawkode.cloud`, with a DNS record, a listener and an entry in the file from D3. Browsers then keep apps apart from each other. Warpgate's sign-in covers all names under `rawkode.cloud`, so only apps behind Warpgate get one. Public websites use other domains.

### D7 Secrets have a folder of their own
The cluster may read `/projects/rawkode-cloud/warpgate` in Infisical and not the folder above it, which holds the admin credentials. In it are the bucket's credentials, the encryption key and the Academy client's secret, all made by the apply. It is an infrastructure project of its own, `infrastructure/warpgate`, with its own Infisical identity for the cluster. Applying it can't change a server, which an apply in `projects/rawkode.cloud` can.

The encryption key protects credentials that Warpgate stores, and the copy in R2 can't be used without it.

### D8 What is removed
The files in `projects/rawkode.cloud/warpgate`, the workflow's check that runs them, and the Academy client `rawkode-cloud`, which belonged to Teleport and has its callback on `rawkode.cloud`. A search for its use comes first.

## Rollout

The bundle on `main` already waits for a release and carries a certificate fix that this needs. It goes out first, by itself.

1. **Merge the bucket, secrets and DNS.** DNS applies itself. David applies the rest (step 1 below).
2. **Merge the Academy change.** It deploys itself. David adds the secret and the role (steps 2 and 3).
3. **Merge and publish the bundle.** David releases it (step 4).
4. **David signs in** and opens Hubble (step 5). Passwords are then turned off, and the old files and the issue are closed.

### Steps only David can do

They need his credentials for 1Password, Cloudflare, the cluster or Academy. The exact commands come with each pull request.

| Step | What | Undo |
| --- | --- | --- |
| 1. Apply the infrastructure | `cuenv i apply` in `infrastructure/warpgate`, after reading its plan. It must show new resources only | Apply the commit before. The bucket is kept |
| 2. Give Academy the client's secret | `infrastructure/warpgate/academy.sh`, which copies it from Infisical to the identity Worker. It also prints the ID that the bundle needs | Delete the Worker secret. The client is then off |
| 3. Give himself the role | `admin` for Warpgate, on Academy's access page | Remove the role |
| 4. Release the bundle | `kubectl apply -f manifests/flux-sync.yaml`. New nodes get the same digest with the next apply in `projects/rawkode.cloud` | Apply the digest before |
| 5. Sign in | At `https://rawkode.cloud`, then open Hubble | |

## The way back

Until a later app moves behind Warpgate, nothing depends on it. Removing it leaves Tartan, `kubectl` and NetBird as they are.

| Problem | Way back |
| --- | --- |
| The release breaks something | Apply the previous digest. Flux removes what the new one added |
| Warpgate misbehaves | Set it to zero copies. Its data stays in R2 |
| An update damages the data | Go back to the older version and restore the copy from before it. An older version can't read a newer database |
| Nobody can sign in | An admin turns passwords on again with `kubectl` and gives the built-in `admin` one |
| The name must be free again | Remove the two DNS records. Browsers follow within minutes |

## Limits

- **Two servers.** If either stops, so does the Kubernetes API, and nothing can be moved to the other. If Warpgate was on the lost one it is down until the API is back. With a third server an admin removes the lost pod, and Warpgate starts on another one. That is by hand, so that two never write to one copy.
- **Up to a second of changes** is lost when a server dies. That can be a sign-in or a line of the log.
- **Removing a role** works at the next sign-in. An admin can end a session at once.
- **Academy must be up** for new sign-ins.
- **Tried on a local cluster on 24 December 2026**, with the same Cilium and Gateway, and stand-ins for Academy and R2: the encrypted hop, WebSockets, the visitor's address, both roles and none, a removed role, a changed email address, a killed pod, a wrong key, an unreachable bucket, an earlier moment, and a password from `kubectl`.
- **Tried live the same day:** sign-in with Academy as `admin`, Hubble, and a deleted pod that came back from R2 with its settings.
- **Not tried live yet:** `operator`, an account without a role, and the way back in with `kubectl`.
