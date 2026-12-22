# Rawkode Cloud

A Talos Kubernetes cluster on Scaleway Elastic Metal, declared in [infrastructure.cue](infrastructure.cue) and run with `cuenv infrastructure`. Every node is a control plane and runs normal workloads.

| What | How people reach it | Who checks the sign-in |
|---|---|---|
| `kubectl` | `https://kubernetes.scaleway.rawkode.cloud:6443` | Kubernetes, using Academy |
| Talos API | NetBird | Talos certificates |
| Websites, such as Tartan | Ports 80 and 443 of every node | Each website |
| Private apps and databases | Warpgate in the cluster (not built yet) | Warpgate, using Academy |

It has two nodes until a third server is available. **With two, losing either one stops the Kubernetes API.** Talos uses the first disk of each server without RAID, and the second disk holds [local volumes](#storage).

[warpgate/](warpgate) still holds the files for the earlier Warpgate server. Nothing here deploys them.

## Plan and apply

Sign in to 1Password and connect NetBird. Add your computer to the NetBird group **Rawkode Cloud operators** in its dashboard.

```sh
cuenv -e production i plan
cuenv -e production i apply
```

Two admin credentials are saved in Infisical under `/projects/rawkode-cloud`: `SCALEWAY_TALOSCONFIG_YAML` and `SCALEWAY_KUBECONFIG_YAML`. Use them for operations and emergencies only.

## Add a node

1. Order an EM-A610R-NVMe in `fr-par-1` in the Scaleway console and name it `rawkode-cloud-control-plane-NN`.
2. Attach it to the private network, which costs €9.99 a month per server:

   ```sh
   export SCW_SECRET_KEY="$(op read op://rawkode.cloud/scaleway/password)"
   scripts/scaleway-network.sh <server-id> <private-ip>
   ```

3. Add it to `_scaleway.controlPlanes` with the VLAN that prints and the MAC address of its public interface.
4. Create `operator.cue` with your public address, as in [If NetBird is down](#if-netbird-is-down). A node joins NetBird only after its first configuration.
5. Install Talos. **This erases both disks.** Without `--erase` it only shows what it would do.

   ```sh
   scripts/scaleway-install.sh <server-id> --erase <server-name>
   ```

6. As soon as port 50000 answers, apply. Until then anyone who finds the node can configure it, because Elastic Metal has no firewall in front of it.
7. Delete `operator.cue` and apply again.

If the server is still running Ubuntu 10 minutes after Scaleway finishes, run the install again.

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

Applying it opens the Talos API to that address and connects to the nodes' public addresses. The nodes only accept that change over NetBird, so this works for adding nodes, or before NetBird goes down. If it is already down, use the Kubernetes API or reinstall the node. Delete the file and apply again to close it.

## Websites

Cilium's Gateway `rawkode-cloud` answers on every node ([gitops/config/gateway.yaml](gitops/config/gateway.yaml)). To add one:

1. Point its DNS name at the public address of every node, without Cloudflare's proxy.
2. Add an HTTPS listener for the name. cert-manager gets its certificate from Let's Encrypt over port 80, so there is no DNS credential.
3. Attach an `HTTPRoute` to that listener from the website's own namespace.

## Storage

The storage class `local-path` keeps a volume on the second disk of the node where it was made. It has no copies: use it only for software that keeps its own on several nodes, or that can lose it.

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

The job summary shows the new digest. Put it in `manifests/flux-sync.yaml`, then run `kubectl apply -f manifests/flux-sync.yaml` as an admin. Run `cuenv -e scaleway i apply` too, so that new nodes get the same digest: on its own it does not update a running cluster.

Tartan is the exception. [gitops/config/tartan.yaml](gitops/config/tartan.yaml) follows the latest release that `projects/tartan` publishes.
