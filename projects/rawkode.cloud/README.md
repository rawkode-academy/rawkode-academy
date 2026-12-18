# Rawkode Cloud

## Run the disposable lab

From a fresh **Linux amd64** checkout, run this one command at the repository root. It uses no Scaleway, Academy, Warpgate or state credentials. It installs hash-verified tools under the ignored `projects/rawkode.cloud/.tmp/bin`, runs `cuenv sync -A` and builds the local provider.

```sh
bash projects/rawkode.cloud/tests/run.sh
```

Prerequisites include Bash, Git, curl, GNU coreutils and tar, gzip, xz, jq, Python 3, OpenSSL, Go 1.27 and Nix with flakes enabled. Allow outbound HTTPS for public tools, modules and schemas. Cuenv CLI 0.92.1 with schema 0.92.0 emits a version warning. The lab uses temporary local state and a 75-minute overall timeout. Run it from a clean checkout. Check the log for skips.

- Expect ten planned lifecycle creates with synthetic inventory, one mock paid POST across a lost reply, refusal and verified import, a ten-resource no-op, drift repair and destructive replacement refusal.
- A real loopback etcd and TLS Kubernetes API server establish 12 [bundled, hash-verified Gateway API CRDs](third_party/gateway-api/README.md), detect a deletion, repair it and return to a no-op. The six-create QEMU plan does not start VMs.
- If `qemu-system-x86_64` with SLIRP is available, the default run also boots one diskless Talos v1.13.14 kernel with software emulation. It checks the maintenance API, verifies that a wrong key fails TLS, and runs a dry run with the serial-console key. Only a random loopback port is forwarded. This guest cannot reach external networks and exits without creating a cluster.

### Boot three disposable Talos VMs

Use the following command **instead** on a dedicated, externally isolated host with the dependencies above, QEMU, OVMF, iproute2, iptables, KVM, TUN and root or non-interactive sudo for the QEMU stage. Only run trusted, reviewed code on that host. Allow at least 8 GiB available memory, three 10 GiB sparse disks with room to grow, two vCPUs per VM, image registry egress and access to Talos CNI downloads. Check both IP families, prevent outside access to the maintenance network and verify that `10.5.0.0/24` is unused. The variable confirms you have verified that isolation.

```sh
ISOLATED_QEMU_LAB=10.5.0.0/24 bash projects/rawkode.cloud/tests/run.sh
```

The probe fails before VM creation when dependencies are missing. The 45-minute VM stage boots three blank maintenance guests and checks each guest’s latest key against its own serial console. Cuenv applies the machine configs, bootstraps etcd once and reconciles Gateway API and Cilium. Require three voting peers, three named Ready nodes, Cilium ready on all three and six unchanged resources on replan. Cleanup targets only the temporary VM state and prints the state path if destruction fails. Inspect that path and retire the disposable host after an interrupted test. The lab never orders hardware or installs Flux, Infisical or Warpgate.

For a hosted attempt, edit the description of a **reviewed, same-repository PR targeting main** and add `Run disposable Talos lab at <full head SHA>` with the exact 40-character commit ID. The job uses a standard disposable public-repository GitHub-hosted Ubuntu runner, the requested head SHA, read-only checkout and no persisted credentials. It checks devices before setup and blocks external ingress to the subnet before boot. A push invalidates the request. To retry the same revision, remove the line, save and then add it again. A skipped job, unsupported host or six-create plan is not VM evidence.

See [lifecycle coverage, migration gaps and recovery](LIFECYCLE.md). The existing Go CLI stays available pending parity. Do not use both controllers on one fleet.

## Production prerequisites

Production requires separate billing, network, hardware, state, credential and destructive-operation approvals. The gateway and identity rollout is separately gated. The local commands above do not authorize either rollout.

The [production inventory](model/production.cue) describes three schedulable Talos control planes. The [order list](../../infrastructure/rawkode-cloud/orders.cue) starts empty. An empty list on a new state buys no servers. Never empty it to pause an existing cluster.

| Change | Review here | Execute with |
| --- | --- | --- |
| Region, network, machines, versions and Academy client | [model](model/production.cue) | `cuenv task preview` |
| VPC, private network, IPAM, orders and workload identity | [infrastructure](../../infrastructure/rawkode-cloud/infrastructure.cue) | `cuenv i plan` and a separate operator apply |
| Install, Talos machines, etcd, Gateway API, Cilium, Flux and ESO | [lifecycle graph](lifecycle/graph.cue) | `cuenv i plan` and a reviewed lifecycle apply |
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

## Review and order hardware

Use a single trusted provisioning host with scw 2.69.0, OpenSSH, curl, OpenSSL, zstd, GNU coreutils, Helm, Flux 2.10.2 and age. Set the operator's `INFISICAL_CLIENT_ID` and `INFISICAL_CLIENT_SECRET` through your secret manager. Use the production Infisical environment and no cuenv `--env` flag. State lives under this project's identity in the existing cuenv-state R2 bucket. Planning uses the read-only state credentials. Apply uses the write credentials. CI has no cloud apply step.

Before any paid operation, build the reviewed local provider with `cuenv task build-provider` in `projects/rawkode.cloud`. Authorize exactly one durable provisioning account for the project. On that host provision a protected, persistent `~/.local/state/rawkode-cloud` directory (0700) with an `authority` file (0600) containing only the project UUID from `model/production.cue`. Initialize it **once**, only after reconciling any existing orders, disks and prior journals. Use storage with exclusive creation, fsync and protected backups. Restrict order and disk access to that authority. A fresh home, stale restore, lost ledger or second host invalidates the fence. Stop and recover the original ledger before further operations.

1. Check the Scaleway account and billing status, available machines and private networks. Account for any previous infrastructure before the first apply. Import existing objects or stop on duplicates. Confirm `10.77.0.0/24` is free and reachable over an isolated provisioning route. The three reservations are `.11` to `.13`.
2. Store `SCW_ACCESS_KEY` and `SCW_SECRET_KEY` in `/projects/rawkode-cloud`. In `infrastructure/rawkode-cloud` review the initial eight resources. There should be a VPC, a private network, three reserved addresses and three Infisical objects. Review the state identity, potential costs and every replacement. cuenv infrastructure is experimental and replaces by deleting first.
3. Run these commands separately. Replace the digest below with the exact value printed by the reviewed plan.

```sh
cuenv i plan
cuenv i apply --expect-plan 'sha256:<reviewed-digest>'
cuenv task quote-cp01
```

4. Check availability, monthly commitment, installation fee and Private Network price in Scaleway. The quote prints provider prices and a proposed `_orders: cp01: {...}` row. Review it against the reservation and append just that row to `orders.cue`. Keep previous rows. The local `cloud_order` provider binds these reviewed IDs to a single durable claim and tags the paid request with a unique correlation ID. Recheck the IDs if the network, address or offer changes.
5. Plan again. Proceed only if the sole addition is the intended protected server. Applying the new digest **orders billable hardware**. An installation failure leaves the server billable. Repeat the quote and review per additional slot. Removing a row plans deletion, which the local provider refuses. Decommission separately under explicit approval.

## Commission the cluster through Cuenv

Use the same reviewed checkout for planning and applying. [Lifecycle and migration](LIFECYCLE.md) lists the coverage, recovery steps and isolated tests. **This is a candidate for lab review.** The Sidero [support matrix](https://docs.siderolabs.com/talos/v1.14/getting-started/support-matrix) marks the end of Talos 1.13 community support on 2026-09-03. Keep v1.13.14 for comparable evidence. Before production, confirm enterprise coverage or separately qualify a supported release.

The operator supplies the following inputs from `projects/rawkode.cloud` after the infrastructure orders are reconciled.

1. Verify all three protected machines against the reviewed orders and provider IDs. Inspect the actual VLAN, EFI boot, `eno1` and the blank `/dev/nvme0n1` serials. Supply rescue access and independently verified SSH host keys in `~/.ssh/rawkode-rescue-known-hosts` on the isolated provisioning host. The provider expects the approved blank machines in rescue mode. It never reboots an arbitrary normal machine into rescue.
2. Enforce external first-boot isolation **before power-on**, including IPv6. Allow only the provisioning host to reach the maintenance API on each reserved private address. Allow the necessary member traffic on the private network. Verify DHCP, expected MAC to IP assignments, egress and denial from outside that boundary. A CUE declaration records the attestation. It cannot create or test physical isolation. Do not commission until this is proven.
3. Generate one fresh `talosctl gen secrets` bundle in a protected location. Store `TALOS_SECRETS_YAML` in the operational Infisical folder, keep an encrypted recovery copy, and calculate `clusterCA` as the lowercase SHA-256 of the DER Talos machine CA. Never regenerate the bundle for retries. Only the independent recovery host should have the bootstrap and administrative credentials. The approved gateway IP and recovery IP are part of the immutable machine revision. The provider also validates the source file before imaging or configuring a server.
4. Provide `ESO_CLIENT_ID` and `ESO_CLIENT_SECRET` for the infrastructure project's restricted workload identity in that same operational folder. Verify the reviewed GHCR platform artifact can be fetched and record its digest without the `sha256:` prefix. Only main publishes the bundle. Confirm Flux can retrieve it and review the observer binding. Keep the gateway disabled until all identity and access gates below pass. Review every secret exposed to `tartan`.
5. Verify the public schematic IDs and compressed raw image hashes for the exact slot, VLAN and Talos version. Use `cuenv task inspect-cp01` and `cuenv task image-cp01` for inventory and public image review, repeating for the other slots. Check the resulting .id and .sha256 files in `.tmp`. No image or machine configuration needs to be handed between steps. Review and retain a complete `_commission.production` row in [commission.cue](commission.cue) against [the schema](lifecycle/graph.cue). Each disk approval binds the server ID and serial. Never put credentials, bundle contents or private keys there.

```cue
_commission: production: {
    clusterCA: "<64 hex digits>"
    isolation: "external-acl-confirmed"
    bootstrap: "initialize-empty-quorum"
    credentialGeneration: 1
    platformDigest: "<64 hex digits>"
    cp01: {
        serverID: "<provider UUID>"
        serial: "<verified disk serial>"
        approveWrite: "install-<provider UUID>-<verified disk serial>"
        vlan: 123 // replace with the observed VLAN
        schematic: "<64 hex digits>"
        imageSHA256: "<64 hex digits>"
    }
    // Supply the same fields with independently reviewed values for cp02 and cp03.
}
```

Use Cuenv 0.92.1, Go 1.27, CUE 0.18.0, scw 2.69.0, talosctl v1.13.14, kubectl v1.36.0, Helm v3.19.0 and Flux 2.10.2. Keep the working tree, local provider binary, reviewed inputs and CLI versions fixed across these commands. Cuenv's digest binds the planned changes. It does not attest the executables, scripts, credentials or ACLs.

```sh
cuenv task build-provider
cuenv i state list
cuenv i plan
# After separate authorization, use exactly the digest reviewed above.
cuenv i apply --expect-plan 'sha256:<reviewed-digest>'
cuenv i plan
```

The first plan should contain exactly **three installation resources**. A durable intent precedes each disk write. Installation verifies the compressed digest and exact decompressed bytes read back from the approved blank disk, records a receipt on the provisioning host, then reboots. Partitions, mounts and signatures block writing, but unlabelled data cannot be detected. The second disk is untouched. Keep the external ACL in place. On each independently authenticated provider console confirm the slot, serial, private address and most recent Talos `server certificate issued` fingerprint. A certificate can rotate after the initial command hint. Use SHA-256 SPKI in standard base64 with its trailing `=`. Never learn the trusted key from the unauthenticated network. Record the three distinct public pins inside the same `_commission.production` object, for example

```cue
enrollment: verified: {
    cp01: "<verified cp01 SPKI>"
    cp02: "<verified cp02 SPKI>"
    cp03: "<verified cp03 SPKI>"
}
```

Review the next plan for seven additional resources, then apply only that reviewed digest. Cuenv passes the verified key to `talosctl apply-config --cert-fingerprint`. A changed pin requires a new independent review. Retain the pins for subsequent plans. Authenticated reads check the running schematic, disk and the active and persisted machine configuration before bootstrap and convergence. Before enabling Warpgate, require `cuenv task health` to verify Flux applied the exact reviewed source revision at the current generation.

The lifecycle uses its own `rawkode-cloud` state identity in the existing private R2 bucket. No lifecycle infrastructure is enabled while `_commission` is empty. Expect ten unchanged resources after both commissioning phases converge. Check every difference, including refreshes. An empty order list, an empty admission or a successful render proves nothing about a running cluster. On interruption, [recover or import before retrying](LIFECYCLE.md#interruption-and-adoption). Never run a second controller against the same fleet.


## Everyday access from a fresh laptop

Ask the gateway operator to verify your immutable Academy subject and link it to a Warpgate account with the `rawkode-cloud-observer` role. A new Academy sign-in grants nothing. You need a browser, an unlocked OS keyring, `kubectl`, [int128/kubelogin](https://github.com/int128/kubelogin) as the `oidc-login` plugin, CUE 0.18.0, cuenv 0.92.1 and Nix. Start with a trusted checkout of the reviewed revision. No VPN, node DNS, cluster CA, Infisical credentials or admin kubeconfig are required.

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
5. Link each approved Academy `sub` explicitly to the named provider, and grant the non-default role only after separate review. Automatic creation is off. Both role mapping tables are empty. Disallow alternate login credentials, API tokens, certificates and tickets for these accounts. The target uses verified TLS, strips impersonation headers and authenticates as the dedicated observer. Flux binds the `academy-observer` role only to the observer service account.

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
