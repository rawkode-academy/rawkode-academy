# Rawkode Cloud

The [production inventory](model/production.cue) describes three schedulable Talos control planes. The [order list](../../infrastructure/rawkode-cloud/orders.cue) starts empty. An empty list on a new state buys no servers. Never empty it to pause an existing cluster.

| Change | Review here | Execute with |
| --- | --- | --- |
| Region, network, machines, versions and Academy client | [model](model/production.cue) | `cuenv task preview` |
| VPC, private network, IPAM, orders and workload identity | [infrastructure](../../infrastructure/rawkode-cloud/infrastructure.cue) | `cuenv i plan` and a separate operator apply |
| Talos, Cilium, Flux, Infisical and kubeconfig | [render](render) | [cuenv tasks](env.cue) calling upstream CLIs |
| External Secrets and Academy RBAC | [gitops](gitops) | Flux from GHCR |

## Inspect without credentials

From the repository root, use its pinned cuenv and Nix runtime. Put CUE 0.18.0, jq, Python 3, talosctl v1.13.14 and kubectl or kustomize on PATH. The checks use a temporary PKI and a fake read-only Scaleway CLI.

```sh
cuenv sync -A
(cd infrastructure/rawkode-cloud && cuenv task preview)
cd projects/rawkode.cloud
cuenv task preview
cuenv task check
cue export ./render -t slot=cp01 -t vlan=123 -e patch --out text
```

The VLAN above is illustrative. `inspect-cp01` resolves the actual attachment. The checks do not order hardware, run Terraform providers against a cloud account or deploy the cluster.

## Commission one machine at a time

Use a trusted Linux workstation with scw 2.69, OpenSSH, curl, OpenSSL, zstd, GNU coreutils, Helm, Flux 2.10.2 and age. Set the operator's `INFISICAL_CLIENT_ID` and `INFISICAL_CLIENT_SECRET` through your secret manager. Use the production Infisical environment and no cuenv `--env` flag. State lives under this project's identity in the existing cuenv-state R2 bucket. Planning uses the read-only state credentials. Apply uses the write credentials. CI has no cloud apply step.

1. Check the Scaleway account and billing status, available machines and private networks. Account for any previous infrastructure before the first apply. Import existing objects or stop on duplicates. Confirm `10.77.0.0/24` is free and reachable over an isolated provisioning route. The three reservations are `.11` to `.13`.
2. Store `SCW_ACCESS_KEY` and `SCW_SECRET_KEY` in `/projects/rawkode-cloud`. In `infrastructure/rawkode-cloud` review the initial eight resources. There should be a VPC, a private network, three reserved addresses and three Infisical objects. Review the state identity, potential costs and every replacement. cuenv infrastructure is experimental and replaces by deleting first.
3. Run these commands separately. Replace the digest below with the exact value printed by the reviewed plan.

```sh
cuenv i plan
cuenv i apply --expect-plan 'sha256:<reviewed-digest>'
cuenv task quote-cp01
```

4. Check availability, monthly commitment, installation fee and Private Network price in Scaleway. The quote prints provider prices and a proposed `_orders: cp01: {...}` row. Review it against the reservation and append just that row to `orders.cue`. Keep previous rows. Scaleway represents network attachments and options as sets, where cuenv 0.92 cannot resolve nested output references. Recheck the IDs if the network, address or offer changes.
5. Plan again. Proceed only if the sole addition is the intended protected server. Applying the new digest **orders billable hardware**. An installation failure leaves the server billable. Repeat the quote and review per additional slot. Removing a row requests deletion. Review and disable protection separately only for an approved decommission.

## Bootstrap

Work from `projects/rawkode.cloud`. Verify the private route, DHCP, host firewall and upstream isolation on IPv4 and IPv6 before booting. Only the provisioning host should reach port 50000 during maintenance. The image requests DHCP on the private VLAN. Check the actual NIC name, VLAN, EFI boot and disk layout in rescue. Verify both the rescue host key and disk serial independently.

For a new cluster generate **one** `talosctl gen secrets` bundle in a protected directory and store its complete YAML under `TALOS_SECRETS_YAML`. Reuse it for every node and retain an encrypted recovery copy offline. Never regenerate it during recovery. Store a short-lived, restricted NetBird enrolment key as `NETBIRD_SETUP_KEY`. Both go under `/projects/rawkode-cloud`. Restrict peer groups and configure DNS for each `production-control-plane-NN.rka.internal` name. Allow observers only TCP 6443 and reserve 50000 for operators. Host rules admit private and overlay ranges, so enforce narrower peer ACLs independently.

```sh
cuenv task inspect-cp01
cuenv task image-cp01
# Boot this server in Scaleway rescue mode before install.
CONFIRM_SERVER=production-control-plane-01 DISK_SERIAL='<verified-serial>' \
  RESCUE_KNOWN_HOSTS=/secure/rescue-known-hosts cuenv task install-cp01
# Wait for Talos maintenance on the isolated private route.
CONFIRM_SERVER=production-control-plane-01 ISOLATED_MAINTENANCE_IP=10.77.0.11 \
  cuenv task join-cp01
```

Installation writes a raw image to the selected OS disk and reboots. The script refuses partitions, signatures and mounts, but cannot identify unlabelled data. Use only verified empty hardware. It never formats the second disk. The first Talos config is sent via the unauthenticated maintenance API. Stop if isolation cannot be verified. After first configuration use authenticated APIs.

Repeat inspect, image, install and join for cp02 and cp03. Bootstrap etcd once, on cp01. The initial API address is that node's private IP.

```sh
CONFIRM_SERVER=production-control-plane-01 cuenv task bootstrap
```

## Platform and access

Deploy the Academy identity update and D1 migration 0031. Verify the issuer, JWKS, RS256 tokens, audience and intended immutable subject. Confirm the main branch published the reviewed GHCR bundle and that Flux can fetch it anonymously. For a private package configure registry authentication first. Only the main branch publishes the bundle.

Issue a client secret for the new `rawkode-cloud-external-secrets` identity out of band. Store its ID and secret as `ESO_CLIENT_ID` and `ESO_CLIENT_SECRET` alongside the operator inputs. The role reads only `/projects/tartan`. The ClusterSecretStore allows only the `tartan` namespace. Verify every secret in that path is safe for workloads before installing. The client secret is kept out of IaC state.

```sh
CONFIRM_SERVER=production-control-plane-01 cuenv task platform
cuenv task health
```

## Get access: NetBird and Academy sign-in

This is the day-to-day read-only path. NetBird provides the private route, Academy signs you in, and Kubernetes RBAC decides what you can do. There is no Warpgate or Teleport dependency for Rawkode Cloud.

1. Enrol your workstation in the approved NetBird group, connect, and confirm that `production-control-plane-01.rka.internal` resolves over the mesh. The observer group should reach Kubernetes on TCP 6443, not the Talos API on TCP 50000.
2. Get the **public Kubernetes CA** from the cluster operator over a trusted channel. Install `kubectl` and the `kubectl oidc-login` plugin. You need an Academy account explicitly granted access; an Academy login alone does not grant a role.
3. From `projects/rawkode.cloud`, generate your profile and make the first API request. When the browser opens, sign in to Academy and finish the local callback.

```sh
KUBE_CA_FILE=/secure/public-kubernetes-ca.pem cuenv task login-cp01
export KUBECONFIG="$HOME/.kube/rawkode-cloud-cp01"
kubectl auth whoami
kubectl auth can-i get pods -A
kubectl auth can-i get secrets -A  # expect no
kubectl get pods -A
```

The profile uses the loopback callback on port 18000, PKCE S256 and the OS keyring. The task refuses to overwrite an existing profile. If cp01 is unavailable, use `login-cp02` or `login-cp03` and select the matching `rawkode-cloud-cp02` or `rawkode-cloud-cp03` kubeconfig. That is manual endpoint selection, not automatic failover.

Before enabling this for operators, verify from a fresh NetBird peer that the named Academy subject can read pods but cannot read secrets, mutate workloads or exec into pods, and that an unassigned Academy account cannot list pods. Check that the audit event identifies the Academy subject, and measure how long an already-issued credential remains usable after removing its RBAC grant. Do not call the login flow live until these checks run against the actual cluster.

Talos maintenance and emergency Kubernetes administration are separate. Use the protected cluster bundle on the isolated provisioning route; rehearse recovery without Academy OIDC or NetBird before relying on it. `cuenv task admin` starts a shell with temporary configs. Exit to remove them. Use `CONTROL_PLANE=cp02` or `cp03` to select a surviving endpoint.

## Maintenance and recovery

- Before any upgrade, run `cuenv task health` and `AGE_RECIPIENT="$recipient" BACKUP_FILE=/secure/etcd.age cuenv task snapshot`. Use a new filename. Copy it off-site. Keep the decryption key and Talos bundle separately. Plaintext staging uses `TMPDIR`, so choose protected temporary storage. An etcd snapshot does not contain persistent volumes.
- Update the reviewed versions in CUE. Run `image-cp01` for the target, then `CONFIRM_SERVER=production-control-plane-01 cuenv task upgrade-cp01`. Wait for health between nodes. Use `upgrade-k8s` separately with the same confirmation after checking version skew.
- Restore only after quorum loss, fencing all old members, selecting a known-good snapshot and rebuilding the recovery node with the original PKI in isolation. Set `CONTROL_PLANE`, `CONFIRM_SERVER`, `CONFIRM_RESTORE=production`, `AGE_IDENTITY` and `BACKUP_FILE` for `cuenv task restore`. This calls Talos bootstrap with the decrypted snapshot. Rejoin clean peers and verify health before restoring traffic. Rehearse on isolated hardware first.

## Remaining before production traffic

All three hosts share fr-par-1. The first node is a bootstrap dependency. Provision a resilient API endpoint, test a failed voter and rehearse restores, schedule off-site backups and validate monitoring and alerts. Confirm rescue boot, VLAN names, image boot, NetBird and Academy login on hardware. No storage class, Mayastor, public ingress, Tartan, Rivet or CI workers are deployed by this change.
