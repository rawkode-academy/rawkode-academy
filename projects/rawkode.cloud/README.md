# Rawkode Cloud

Two separate Talos Kubernetes clusters, run with `cuenv infrastructure`:

- `production`: three nodes on Hetzner Cloud, declared in [infrastructure.cue](infrastructure.cue)
- `scaleway`: one node on Scaleway Elastic Metal, declared in [scaleway.cue](scaleway.cue). See [Scaleway](#scaleway).

They share versions, Cilium, the Flux bundle and Academy roles. The rest of this page is about `production` unless it says otherwise.

| What | How people reach it | Who checks the sign-in |
|---|---|---|
| `kubectl` | `https://kubernetes.rawkode.cloud:6443` | Kubernetes, using Academy |
| Talos API | NetBird | Talos certificates |
| Private apps and databases | Warpgate in the cluster (not built yet) | Warpgate, using Academy |

[warpgate/](warpgate) still holds the files for the earlier Warpgate server. Nothing here deploys them.

## Before the first apply

1. Sign in to 1Password. The plan and apply read:
   - `op://Employee/Hetzner/api-token`: a read and write token for the Hetzner project
   - `op://Employee/netbird-access-token/password`: a NetBird personal access token from an admin
   - `op://Employee/Infisical/machine-identity`, `op://Employee/Cloudflare/api-tokens/all-access` and the state bucket's keys
2. In Infisical under `/projects/rawkode-cloud`, archive and remove any old `TALOSCONFIG_YAML` and `KUBECONFIG_YAML`.
3. Install NetBird on your computer and connect it.
4. Upload the Talos image:

   ```sh
   cuenv -e production t talos-image
   ```

## Create the cluster

Your computer must be in the NetBird group **Rawkode Cloud operators** before the Talos steps run. The first apply creates that group, so add your computer to it in the NetBird dashboard as soon as it appears. The Talos steps retry for 10 minutes.

```sh
cuenv -e production i plan
cuenv -e production i apply
```

This creates the servers, configures Talos, bootstraps etcd and installs Cilium and Flux. If the Talos steps time out, fix the NetBird connection and apply again.

It also saves two admin credentials in Infisical under `/projects/rawkode-cloud`: `TALOSCONFIG_YAML` and `KUBECONFIG_YAML`. Use them for operations and emergencies only.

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

Create `operator.cue`, which Git ignores, with your public address, then apply. It opens the Talos API to that address and connects to the nodes' public addresses.

```cue
package cuenv

_operatorCIDRs: ["203.0.113.7/32"]
```

Delete the file and apply again to close it.

The NetBird setup key works once, for a day. To rebuild the NetBird server, replace `netbird_key` as well. Restart the new server once its private network is attached: Ubuntu only sets that network up at boot, and until then nothing behind the server answers.

## Scaleway

`kubectl` uses `https://kubernetes.scaleway.rawkode.cloud:6443`. A role for **Rawkode Cloud** in Academy applies to both clusters. The admin credentials are `SCALEWAY_TALOSCONFIG_YAML` and `SCALEWAY_KUBECONFIG_YAML` in Infisical.

To install a server ordered in the Scaleway console:

1. Attach it to the private network, which costs €9.99 a month per server, then add it to `_scaleway.controlPlanes` in `scaleway.cue` with the VLAN this prints and the MAC address of its public interface:

   ```sh
   export SCW_SECRET_KEY="$(op read op://rawkode.cloud/scaleway/password)"
   scripts/scaleway-network.sh <server-id> <private-ip>
   ```

2. Create `operator.cue` with your public address, as in [If NetBird is down](#if-netbird-is-down). The node joins NetBird only after its first configuration.
3. Install Talos. **This erases both disks.** Without `--erase` it only shows what it would do.

   ```sh
   scripts/scaleway-install.sh <server-id> --erase <server-name>
   ```

4. As soon as port 50000 answers, apply. Until then anyone who finds the node can configure it, because Elastic Metal has no firewall in front of it.

   ```sh
   cuenv -e scaleway i apply
   ```

5. Check your computer is in the NetBird group **Rawkode Cloud operators**, then delete `operator.cue` and apply again. From then on the Talos API is reached over NetBird.

The cluster has one node, so it is down whenever that node is. Talos uses the first disk without RAID, and the second disk is unused.

## Upgrades

- **Talos and Kubernetes:** change `_talosVersion` or `_kubernetesVersion` and apply. Nodes are upgraded one at a time. Leave `_bootTalosVersion` alone: changing it replaces the servers.
- **Cilium:** change the version in `scripts/cilium.sh`, run `cuenv t cilium`, review the diff and apply. Talos only adds missing manifests, so run `talosctl upgrade-k8s` or apply the file yourself to update a running cluster.
- **Gateway API:** keep the version in `_extraManifests` the same as the one in Cilium's `go.mod`. After applying, run `kubectl apply --server-side --force-conflicts -f` with that URL and restart `cilium-operator`, which only checks for these resources when it starts.

## Release the Flux bundle

Flux applies [gitops/](gitops) from an OCI bundle pinned by digest in [manifests/flux-sync.yaml](manifests/flux-sync.yaml). To publish a reviewed commit on main:

```sh
gh workflow run rawkode-cloud.yml --ref main -f publish=true -f reviewed_sha="$REVIEWED_SHA"
```

The job summary shows the new digest. Put it in `manifests/flux-sync.yaml`.
