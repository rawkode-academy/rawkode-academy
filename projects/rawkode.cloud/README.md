# Rawkode Cloud

The [production inventory](model/production.cue) describes three schedulable Talos control planes. The [order list](../../infrastructure/rawkode-cloud/orders.cue) starts empty. An empty list on a new state buys no servers. Never empty it to pause an existing cluster.

| Change | Review here | Execute with |
| --- | --- | --- |
| Region, network, machines, versions and Academy client | [model](model/production.cue) | `cuenv task preview` |
| VPC, private network, IPAM, orders and workload identity | [infrastructure](../../infrastructure/rawkode-cloud/infrastructure.cue) | `cuenv i plan` and a separate operator apply |
| Talos, Cilium, Flux, Infisical and kubeconfig | [render](render) | [cuenv tasks](env.cue) calling upstream CLIs |
| External Secrets and gateway RBAC | [gitops](gitops) | Flux from GHCR |

## Inspect without credentials

From the repository root, use its pinned cuenv and Nix runtime. Put CUE 0.18.0, jq, Python 3, OpenSSL, talosctl v1.13.14 and kubectl or kustomize on PATH. Install Warpgate v0.32.0 for the offline configuration checks. CI pins its Linux binary by SHA-256. The checks use a temporary PKI and a fake read-only Scaleway CLI.

```sh
cuenv sync -A
(cd infrastructure/rawkode-cloud && cuenv task preview)
cd projects/rawkode.cloud
cuenv task preview
cuenv task check
cuenv task warpgate
```

The tests render all three machines with synthetic sources, replay the client migrations in SQLite and check the resulting firewall, login file, gateway resources and Flux RBAC. The Warpgate checks use a dummy web credential and a disposable TLS pair. No cloud plan or deployment runs here.

## Approve private access before commissioning

No source addresses are approved in this change. In a separate reviewed `render/approved.cue` file in package `render`, supply both `#ApprovedSources.gateway` and `#ApprovedSources.recovery` as bare IPv4 addresses. Use distinct, reserved RFC1918 hosts as observed after routing, outside member, service and pod allocations. Verify real subnet boundaries, ownership and route isolation independently. Never use the fixture addresses as defaults. [CUE](render/sources.cue) refuses missing, public, shared, member and range inputs. Inspection, imaging, installation, join and image upgrade stop before changing a host when sources are absent.

| Destination on each node | Allowed private source hosts |
| --- | --- |
| Kubernetes TCP 6443 | Warpgate, the three control planes and the isolated bootstrap/recovery host for direct emergency administration |
| Talos TCP 50000 | Isolated recovery host only |
| TCP 50001, 2379, 2380, 10250 | Three control planes only |

Every rule uses individual /32 addresses. Keep both management APIs off the public interface with upstream filtering before first boot. The Talos host firewall is only available after configuration.

**First-boot gate.** Before booting the image, verify external filtering and isolation of the maintenance VLAN on IPv4 and IPv6. Keep public and gateway paths closed during maintenance. Prove only the isolated recovery host can reach the unauthenticated Talos API before sending the first configuration. Stop if the external controls or source addresses cannot be verified.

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

For a new cluster generate **one** `talosctl gen secrets` bundle in a protected directory and store its complete YAML under `TALOS_SECRETS_YAML` in `/projects/rawkode-cloud`. Reuse it for every node and retain an encrypted recovery copy offline. Never regenerate it during recovery. Only the isolated recovery host should have bootstrap or administrative credentials.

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

Confirm the main branch published the reviewed GHCR bundle and that Flux can fetch it anonymously. For a private package configure registry authentication first. Only the main branch publishes the bundle.

Issue a client secret for the new `rawkode-cloud-external-secrets` identity out of band. Store its ID and secret as `ESO_CLIENT_ID` and `ESO_CLIENT_SECRET` alongside the operator inputs. The role reads only `/projects/tartan`. The ClusterSecretStore allows only the `tartan` namespace. Verify every secret in that path is safe for workloads before installing. The client secret is kept out of IaC state.

```sh
CONFIRM_SERVER=production-control-plane-01 cuenv task platform
cuenv task health
```

## Everyday access from a fresh laptop

Ask the gateway operator to verify your immutable Academy subject and link it to a Warpgate account with the `rawkode-cloud-observer` role. A new Academy sign-in grants nothing. You need a browser, an unlocked OS keyring, `kubectl`, [int128/kubelogin](https://github.com/int128/kubelogin) as the `oidc-login` plugin, CUE 0.18.0, cuenv 0.92.0 and Nix. Start with a trusted checkout of the reviewed revision. No VPN, node DNS, cluster CA, Infisical credentials or admin kubeconfig are required.

Run from the repository root after the rollout gates below have passed.

```sh
cuenv sync -A
cd projects/rawkode.cloud
kubectl oidc-login get-token --help
cuenv task login
export KUBECONFIG="$HOME/.kube/rawkode-cloud-production"
kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}'
kubectl auth whoami
kubectl get pods -A
```

Check for `https://access.rawkode.cloud:8443/rawkode-cloud-production` before signing in. The first request starts the browser flow with Academy. Keep TCP 18000 free on loopback. The public `rawkode-cloud-kubectl` client uses exactly `http://127.0.0.1:18000/`, S256 PKCE and the system keyring. Use the CUE-generated profile. The v0.32.0 UI download skips server certificate verification and lacks the required callback and PKCE options. The task creates a separate 0600 file and refuses overwrite. Review an existing profile before moving it aside. To log out, run `kubectl oidc-login clean` (clears the plugin cache), then sign out of Academy and Warpgate in the browser.

Expect Kubernetes to identify `system:serviceaccount:warpgate-access:observer`. Each of the following checks must return **no**. Test against the deployed policy because other bindings can grant extra access.

```sh
kubectl auth can-i get secrets -A
kubectl auth can-i list secrets -A
kubectl auth can-i patch deployments.apps -n default
kubectl auth can-i create pods -n default
kubectl auth can-i create pods --subresource=exec -n default
kubectl auth can-i create pods --subresource=portforward -n default
kubectl auth can-i impersonate users
```

## External gateway and identity

Run Warpgate **v0.32.0 outside this cluster**. This change proposes the DNS name, ports and secret reference. It creates no host, DNS record, gateway user, credential or route. Run `cuenv task warpgate` in this project for a new private review directory under `.tmp`. Keep both files out of the Flux bundle.

1. Reserve `access.rawkode.cloud` for the gateway with a publicly trusted certificate. Route TCP 443 to the web listener and TCP 8443 directly to the native [Kubernetes listener](https://warpgate.null.page/targets/kubernetes/). Preserve the target path. Restrict administrative access and isolate gateway egress from recovery. Distribute only the public cluster CA to the gateway's OS trust store. Verify the server chain and IP SAN for `10.77.0.11` before enabling the private target. Stop on any mismatch.
2. Review `daemon-fragment.yaml` against the host configuration, including existing providers and listener settings. Mount the listener certificate and private key at the configured paths relative to the daemon configuration. Create one high-entropy confidential web secret out of band. Bind it as the Academy Worker secret `RAWKODE_CLOUD_WARPGATE_SECRET`. Have the gateway's secret manager supply the same value in `sso_providers[0].provider.client_secret` only in the protected runtime config, e.g. a service-only 0600 file in memory. Warpgate expects the actual field there. The review fragment alone fails `warpgate check`. Never pass a secret in a CUE tag, argument, task output, state, persistent render, debug log or shell history. Rotate both ends together.
3. Deploy Academy migrations 0031 and 0032 and the matching Worker in a separately approved rollout. The web client `rawkode-cloud-warpgate` has exactly `https://access.rawkode.cloud/@warpgate/api/sso/return` as its callback. Its D1 row is disabled and secretless for foreign keys. Better Auth uses the trusted runtime entry, disabled when the binding is absent. The legacy Teleport registration is independent. Validate discovery at `https://id.rawkode.academy`, JWKS, RS256, timestamps, issuer, subjects and audiences. Only the public kubectl ID is in `additional_trusted_audiences`. [Warpgate's verifier](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-sso/src/sso.rs) also accepts its own web audience. Protect web tokens accordingly.
4. Validate `resources.yaml` with `warpgate config validate <directory>/resources.yaml`. Review the role and target against the gateway database before any separately authorized reconciliation. Configure the external Vault backend named `vault` with read access only to the designated path. A separate trusted issuer must rotate a short-lived Kubernetes TokenRequest for `warpgate-access/observer` into `secret://vault/kv/rawkode-cloud#observer`. Use the API server's audience. Keep issuance privileges away from the gateway. Verify renewal, cache refresh and expiry before use. No long-lived token Secret or privileged kubeconfig belongs on the gateway.
5. Link each approved Academy `sub` explicitly to the named provider, and grant the non-default role only after separate review. Automatic creation is off. Both role mapping tables are empty. Disallow alternate login credentials, API tokens, certificates and tickets for these accounts. The target uses verified TLS, strips impersonation headers and authenticates as the dedicated observer. Flux keeps the existing `academy-observer` role and binding names and replaces the former user subject.

## Gates before enabling access

- **Network.** Prove the private allowlists from the gateway, isolated recovery host, all three members, a different private client and the public Internet over IPv4 and IPv6. Confirm the gateway cannot reach Talos. Verify DHCP, source preservation, anti-spoofing, etcd and node health. From a regular Pod on each member, verify DNS, TLS and an authorized read through `https://kubernetes.default.svc` with Cilium active. If unreachable, inspect routing and source translation. Keep the private /32 allowlists intact.
- **Legacy access.** Rebuild images from the new schematic. On existing installations explicitly remove the old extension configuration, overlay rules and direct API-server OIDC flags on every node, then verify the reconciled binding has no Academy user. Omission from a patch may leave existing configuration intact. Revoke old enrollment credentials and peer access. Prove direct Academy tokens and old profiles no longer work.
- **Academy exchanges.** Exercise the pinned Academy build (Better Auth 1.6.13) through its authorization and token endpoints with a fresh code per attempt. The public client must succeed with the exact loopback, S256, matching verifier and no secret. Reject absent or plain PKCE, duplicate parameters, altered redirects and missing or incorrect verifiers. The web client must succeed with its exact callback and correct secret, and fail with a missing or wrong secret even with valid PKCE. Record outcomes without codes, tokens or secrets.
- **Gateway authorization.** Repeat the laptop checks with assigned and unassigned accounts. Deny an unlinked subject, a linked account without the role, unrelated audiences (including Teleport), wrong issuer and expired tokens. Test bad certificates on both hops and confirm no impersonation. Check actual kubectl operations in a disposable namespace.
- **Vault and rotation.** Warpgate [stores Vault authentication in its database](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-db-entities/src/SecretBackend.rs). Restrict database and backup access, verify encryption at rest and rehearse credential rotation. Require verified Vault TLS, a nonempty path allowlist and least-privilege Vault policy. Verify the TokenRequest issuer can mint only for the observer. Check the issued audience and expiry, then prove requests for another account, a different audience or an excessive lifetime cannot yield out-of-policy credentials. Verify the gateway cannot mint tokens. Rotate before expiry under load and prove refresh and expiry behavior. The [upstream client cache](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-protocol-kubernetes/src/server/mod.rs) can reuse a client carrying the previous token for up to five minutes, independently of user authorization.
- **Role removal.** Warpgate can reuse [correlated authorization](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-protocol-kubernetes/src/correlator.rs) after a role is removed. `kubernetes.session_max_age: 5m` limits reuse from session creation. It does not guarantee an existing watch closes within five minutes. Start a watch, remove only the role and time two outcomes separately while a second operator generates test events. Record when new requests from the same client first stay denied and when the original watch stops delivering events. Distinguish a watch reconnect from the original stream. Test account disablement, explicit session termination and gateway restart separately. Block rollout until both timings meet the approved limits.
- **Audit.** Correlate the Warpgate subject, account, session, time, target, verb and path with API audit events for the shared service account. Verify redaction and retention, including failed requests. Block rollout if attribution cannot be demonstrated.
- **Independent recovery.** With Academy, Warpgate and its secret backend unavailable, use the isolated host and offline Talos bundle. Prove authenticated Talos access, emergency Kubernetes administration, snapshot restore and endpoint failover. `cuenv task admin` uses temporary configs. Exit the shell to remove them. Set `CONTROL_PLANE=cp02` or `cp03` for a surviving endpoint. The normal cuenv tasks require Infisical, so also rehearse offline recovery with the retained bundle and trusted local tools. If a gate fails, disable the gateway target and use isolated recovery. Never reopen public or overlay access.

## Maintenance and recovery

- Before any upgrade, run `cuenv task health` and `AGE_RECIPIENT="$recipient" BACKUP_FILE=/secure/etcd.age cuenv task snapshot`. Use a new filename. Copy it off-site. Keep the decryption key and Talos bundle separately. Plaintext staging uses `TMPDIR`, so choose protected temporary storage. An etcd snapshot does not contain persistent volumes.
- Update the reviewed versions in CUE. Run `image-cp01` for the target, then `CONFIRM_SERVER=production-control-plane-01 cuenv task upgrade-cp01`. Wait for health between nodes. Use `upgrade-k8s` separately with the same confirmation after checking version skew.
- Restore only after quorum loss, fencing all old members, selecting a known-good snapshot and rebuilding the recovery node with the original PKI in isolation. Set `CONTROL_PLANE`, `CONFIRM_SERVER`, `CONFIRM_RESTORE=production`, `AGE_IDENTITY` and `BACKUP_FILE` for `cuenv task restore`. This calls Talos bootstrap with the decrypted snapshot. Rejoin clean peers and verify health before restoring traffic. Rehearse on isolated hardware first.

## Remaining before production traffic

All three hosts share fr-par-1. The first node is a bootstrap dependency. Provision a resilient API endpoint, test a failed voter and rehearse restores, schedule off-site backups and validate monitoring and alerts. Confirm rescue boot, VLAN names, image boot, Warpgate and Academy login on hardware. No storage class, Mayastor, public ingress, Tartan, Rivet or CI workers are deployed by this change.
