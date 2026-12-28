# Rawkode Cloud

A Talos Kubernetes cluster on Scaleway Elastic Metal, declared in [infrastructure.cue](infrastructure.cue) and run with `cuenv infrastructure`. Every node is a control plane and runs normal workloads.

| What | How people reach it | Who checks the sign-in |
|---|---|---|
| `kubectl` | `https://kubernetes.rawkode.cloud:6443` | Kubernetes, using Academy |
| Talos API | NetBird | Talos certificates |
| Websites, such as Tartan | Ports 80 and 443 of every node | Each website |
| Private apps, such as Hubble and [OpenClaw](#openclaw) | [Warpgate](#warpgate) at `https://rawkode.cloud` | Warpgate, using Academy |

It has two nodes until a third server is available. **With two, losing either one stops the Kubernetes API.** Talos uses the first disk of each server without RAID, and the second disk holds [local volumes](#storage).

## Plan and apply

Sign in to 1Password and connect NetBird. Add your computer to the NetBird group **Rawkode Cloud operators** in its dashboard.

```sh
cuenv -e production i plan
cuenv -e production i apply
```

**Read the whole plan before you apply.** An apply changes the configuration of the running servers, one after the other. With two servers, losing either one stops the Kubernetes API and Tartan. Main can hold changes that nobody has applied yet, so the plan can show more than your own change. Stop if it does, or if it replaces or removes a server.

> **Not now (24 December 2026):** main holds server changes that haven't been applied, such as leaving out the third server. Don't apply until Tartan's pull request 81 is merged, its engines are ready again and someone has reviewed the plan. Remove this note after that apply.

Two admin credentials are saved in Infisical under `/projects/rawkode-cloud`: `SCALEWAY_TALOSCONFIG_YAML` and `SCALEWAY_KUBECONFIG_YAML`. Use them for operations and emergencies only.

## Add a node

1. Order an EM-A610R-NVMe in `fr-par-1` in the Scaleway console and name it `rawkode-cloud-control-plane-NN`.
2. Attach it to the private network, which costs €9.99 a month per server:

   ```sh
   export SCW_SECRET_KEY="$(op read op://rawkode.cloud/scaleway/password)"
   scripts/scaleway-network.sh <server-id> <private-ip>
   ```

3. Add it to `_scaleway.controlPlanes` with its ID in a comment above it, the VLAN that prints and the MAC address of its public interface.
4. Install Talos and join it. **This erases both disks.** Without `--erase` it checks the server and shows the plan.

   ```sh
   scripts/scaleway-join.sh <NN> --erase <server-name>
   ```

It takes 30 to 45 minutes and is safe to run again. It opens the new node's Talos API to your public address until the node is on NetBird. Between the install and its first configuration anyone who finds the node can configure it, because Elastic Metal has no firewall in front of it, so leave the script running.

If the server is still running Ubuntu 10 minutes after Scaleway finishes, stop the script and run it again.

## Use kubectl

Install [kubelogin](https://github.com/int128/kubelogin) as `kubectl oidc-login` (`kubelogin-oidc` in nixpkgs), then use [kubeconfig.yaml](kubeconfig.yaml). It holds no credentials.

```sh
export KUBECONFIG="$PWD/kubeconfig.yaml"
kubectl auth whoami
```

An Academy admin must first give the person a role for **Rawkode Cloud**. Kubernetes refuses everyone else. The role arrives as the group `academy:<role>`, and [gitops/academy.yaml](gitops/academy.yaml) sets what each one may do:

- `observer`: read-only, without Secrets
- `admin`: full control of the cluster

Removing a role takes effect when the current sign-in expires, within an hour.

## If NetBird is down

Create `operator.cue`, which Git ignores, with your public address:

```cue
package cuenv

_operatorCIDRs: ["203.0.113.7/32"]
```

Applying it opens the Talos API to that address and connects to the nodes' public addresses. The nodes only accept that change over NetBird, so this works before NetBird goes down. If it is already down, use the Kubernetes API or reinstall the node. Delete the file and apply again to close it.

## Websites

Cilium's Gateway `rawkode-cloud` answers on every node ([gitops/config/gateway.yaml](gitops/config/gateway.yaml)). To add one:

1. Point its DNS name at the public address of every node, without Cloudflare's proxy.
2. Add an HTTPS listener for the name. cert-manager gets its certificate from Let's Encrypt over port 80, so there is no DNS credential.
3. Attach an `HTTPRoute` to that listener from the website's own namespace.

Names under `rawkode.cloud` are only for apps behind Warpgate, whose sign-in covers all of them. Other websites use other domains.

## Warpgate

[Warpgate](https://warpgate.null.page) is the way in to private apps. People sign in at `https://rawkode.cloud` with Rawkode Academy ID and need a role for **Warpgate** in Academy, which counts from their next sign-in:

- `operator`: opens the apps
- `admin`: also manages Warpgate
- `openclaw`: opens [OpenClaw](#openclaw), and only that. The other two don't

`kubectl` doesn't go through it. The manifests are in [gitops/config/warpgate](gitops/config/warpgate). Its bucket, secrets and Infisical identity are in [infrastructure/warpgate](../../infrastructure/warpgate), which is applied by itself and never touches a server.

To put an app behind it:

1. Point `<app>.rawkode.cloud` at every node in [the zone's DNS](../../infrastructure/dns/domains/rawkode.cloud.cue).
2. Add a listener for the name to [gateway.yaml](gitops/config/gateway.yaml), and the name to [route.yaml](gitops/config/warpgate/route.yaml).
3. Add the app to [apps.yaml](gitops/config/warpgate/apps.yaml).
4. Let Warpgate reach it in [network-policy.yaml](gitops/config/warpgate/network-policy.yaml).

Accounts, settings and the log are in SQLite, which [Litestream](https://litestream.io) copies to a private R2 bucket about once a second and restores before each start. Warpgate doesn't start if it can't read the bucket or has the wrong encryption key.

**After losing a node for good**, let another one start Warpgate. Be sure that the node is off, because two copies would write to one bucket:

```sh
kubectl -n warpgate delete pod warpgate-0 --force
```

**To go back to an earlier moment** of the last 30 days, restore a copy in the running pod, look at it, then send it to the bucket as the newest state:

```sh
kubectl -n warpgate exec warpgate-0 -c litestream -- litestream restore -timestamp 2026-12-24T12:00:00Z -o /data/earlier.db /data/db/db.sqlite3
kubectl -n warpgate exec warpgate-0 -c litestream -- sqlite3 /data/earlier.db 'SELECT username FROM users'
kubectl -n warpgate exec warpgate-0 -c litestream -- sqlite3 /data/db/db.sqlite3 '.restore /data/earlier.db'
kubectl -n warpgate delete pod warpgate-0
```

**If nobody can sign in with Academy**, turn passwords on and give the built-in `admin` one. Don't pick a person's own account: it could then no longer sign in with Academy.

```sh
kubectl -n warpgate exec warpgate-0 -c litestream -- sqlite3 /data/db/db.sqlite3 "UPDATE parameters SET password_login_mode = 'Enabled'"
kubectl -n warpgate exec -it warpgate-0 -c warpgate -- warpgate --skip-securing-files recover-access admin
```

Turn passwords off again in Warpgate's settings afterwards.

## OpenClaw

[OpenClaw](https://docs.openclaw.ai) is David's assistant, at `https://openclaw.rawkode.cloud` behind Warpgate. It is for one person: everybody who gets in shares its memory and can administer it. The manifests are in [gitops/config/openclaw](gitops/config/openclaw), its bucket and secrets in [infrastructure/openclaw](../../infrastructure/openclaw).

- **It reads what strangers write, so treat it as if it could be tricked.** [network-policy.yaml](gitops/config/openclaw/network-policy.yaml) keeps it away from everything here. Add the public address of each new server there.
- **Its settings** are in [openclaw.json](gitops/config/openclaw/openclaw.json). What is changed on the website lasts until the next start.
- **To stop it**, set it to zero copies. Its data stays. To be sure, disconnect it in [ChatGPT's settings](https://chatgpt.com/settings/usage) too.

```sh
kubectl -n openclaw scale statefulset/openclaw deployment/commands --replicas 0
```

**Commands** run in a pod of their own, `commands`, which holds no secret, no conversation and no memory. There are two assistants: `main` talks and remembers, and sends what needs a command to `shell`. You can also talk to `shell` directly.

- **Its files last as long as the pod**, at most until the next release that changes it. Have it put what is worth keeping into the chat.
- **Never give a chat "Full access" to commands on the gateway**, and leave the terminal off. Both would run next to OpenClaw's own process, where the ChatGPT sign-in and every conversation are. No assistant can change that, only an administrator.
- **To add a tool**, change [commands/Dockerfile](commands/Dockerfile), merge it, start `commands-image` in Tartan's **Builds**, and put the digest from the end of its log in [commands.yaml](gitops/config/openclaw/commands.yaml).
- **To replace the SSH keys** between the two pods, delete the Secrets `commands-client-key` and `commands-host-key`, then both pods.

**Connect ChatGPT**, once, and again if a restore brought back an old sign-in. It takes a computer with `kubectl`, because ChatGPT sends the browser back to an address on `localhost` that only OpenClaw's pod answers. You have 5 minutes:

1. On the website, open **Settings → Models**, choose the agent `main`, then **Connect provider → OpenAI → Sign in with ChatGPT**. Not the Codex login, which these settings can't use.
2. Approve it. The browser ends on a page at `localhost` that doesn't load. Leave it open.
3. Forward the port in its address, which changes every time, then reload the page:

```sh
kubectl -n openclaw port-forward openclaw-0 PORT
```

OpenClaw's own `models auth login` doesn't work here, because it needs a gateway with a token or password.

**Copies.** Every hour it sends an encrypted copy of its data to a private R2 bucket, which keeps the newest of each of the last 14 days and 8 weeks. `Sent a copy` in the log of the container `copies` says that it worked.

**To restore one**, stop OpenClaw, run [restore.yaml](gitops/config/openclaw/restore.yaml) and start it again. It takes the newest copy unless you name one in the file, and puts the data that was there aside on the same volume. After losing a server for good, first delete what still points to it with `kubectl -n openclaw delete pod openclaw-0 --force` and `kubectl -n openclaw delete pvc data-openclaw-0`.

```sh
kubectl -n openclaw scale statefulset openclaw --replicas 0
kubectl apply -f gitops/config/openclaw/restore.yaml
kubectl -n openclaw logs restore -f
kubectl -n openclaw delete pod restore
kubectl -n openclaw scale statefulset openclaw --replicas 1
```

**To update it**, change the image in `openclaw.yaml` and `restore.yaml` to the newest `extended-stable` release. Wait for a new copy before you release it, because an older version may not read newer data.

## Storage

The storage class `local-path` keeps a volume on the second disk of the node where it was made. It has no copies: use it only for software that keeps its own on several nodes, or that can lose it.

## Node metrics

[gitops/node-metrics](gitops/node-metrics) runs a small OpenTelemetry Collector on every node. Once a minute it asks the node's kubelet for the CPU, memory, system disk and network use of the whole node and sends them to the [telemetry collector](../rawkode.tools/telemetry-collector), which keeps them for 90 days in `telemetry.metrics` as project `rawkode-cloud`, with the node's name in `instance`. They are there to decide when the cluster needs more hardware. The second disk isn't included: the kubelet reports only the system disk.

It signs in with a service account token. The telemetry collector's `wrangler.jsonc` lists that account and the cluster's keys, so add the account there and deploy it before you release a bundle that uses another one.

## Secrets

An `ExternalSecret` reads from Infisical through the `ClusterSecretStore` named `infisical`. The cluster signs in with a Kubernetes service account and stores no Infisical credential. To let another website read its folder, add the folder to `_infisical.clusterReads` in `infrastructure.cue` and its namespace to [gitops/config/secrets.yaml](gitops/config/secrets.yaml).

## Upgrades

- **Talos and Kubernetes:** change `_talosVersion` or `_kubernetesVersion` and apply. Nodes are upgraded one at a time. Leave `bootTalosVersion` alone.
- **Cilium:** change the version in `scripts/cilium.sh`, run `cuenv t cilium`, review the diff and apply. Talos only adds missing manifests, so run `talosctl upgrade-k8s` or apply the file yourself to update a running cluster.
- **Gateway API:** keep the version in `_extraManifests` the same as the one in Cilium's `go.mod`. After applying, run `kubectl apply --server-side --force-conflicts -f` with that URL and restart `cilium-operator`, which only checks for these resources when it starts.

## Release the Flux bundle

Flux applies [gitops/](gitops) from an OCI bundle pinned by digest in [manifests/flux-sync.yaml](manifests/flux-sync.yaml). To publish a reviewed commit on main:

```sh
gh workflow run rawkode-cloud.yml --ref main -f publish=true -f reviewed_sha="$REVIEWED_SHA"
```

The job summary shows the new digest. Put it in `manifests/flux-sync.yaml`, then run `kubectl apply -f manifests/flux-sync.yaml` as an admin. That is the whole release.

Don't run `cuenv -e production i apply` for it. The digest is also part of the servers' configuration, but only a new server reads it from there. Until the next apply, every plan shows that difference. Apply it before you [add a node](#add-a-node), after [reading the plan](#plan-and-apply).

Tartan is the exception. [gitops/config/tartan.yaml](gitops/config/tartan.yaml) follows the latest release that [tartan/monorepo](https://code.rawkode.dev/tartan/monorepo) publishes, so a Tartan release needs no new bundle.
