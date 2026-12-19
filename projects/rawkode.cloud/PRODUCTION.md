# Run on Scaleway

**A reviewed draft can supply the platform bundle before merge.** The release operator must publish the exact approved digest and confirm anonymous read access before production apply. This draft has not published a bundle. Live Scaleway, Infisical, R2, Talos, Vault and Academy commissioning are outstanding.

The production project is `infrastructure/rawkode-cloud`. From the repository root, after the one-time setup below, run

```sh
cd infrastructure/rawkode-cloud
cuenv infra apply
```

**This can buy three monthly Elastic Metal servers in fr-par-1 and write their boot disks.** Use the interactive confirmation. Check the plan for 25 resources on a brand-new deployment, including three `cloud_order` entries, six installation and machine resources and `cloud_warpgate.warpgate`. Stop on unexpected replacements or deletes. An eight-resource preview means the production inventory is missing. Apply is blocked in that case. An unchanged plan should follow a successful apply.

One Cuenv graph owns networking, IPAM, protected orders, workload identity, Talos, etcd, Gateway API, Cilium, Flux, External Secrets and the external Warpgate service. The gateway runs on a **separately supplied Linux host**. This graph does not buy a fourth server, create DNS, issue public certificates, deploy Academy or grant anyone access. Both managed listeners stay on loopback even after a restart. External access requires a separate approved ingress change.

## Release the platform bundle

### Prepare offline from the reviewed draft

On an isolated build host without registry or cloud credentials, check out the exact reviewed 40-character head from the PR. Compare the commit and checksum in the successful **Rawkode Cloud** validation log (search for `Offline platform bundle`). In the repository root set `REVIEWED_SHA` and `PLATFORM_DIGEST` to those independently reviewed values. Use lowercase hex with no `sha256:` prefix.

```sh
set -eu
test "$(git rev-parse HEAD)" = "${REVIEWED_SHA:?Set the approved full PR commit}"
bundle=projects/rawkode.cloud/ops/bundle.py
layout="$(mktemp -d)/platform"
python3 -I "$bundle" build "$REVIEWED_SHA" "$layout"
python3 -I "$bundle" check "$REVIEWED_SHA" "$layout" "${PLATFORM_DIGEST:?Set the approved manifest digest}"
```

The build writes only a local OCI layout. It accepts exactly `academy.yaml`, `external-secrets.yaml` and `kustomization.yaml` from the signed-off Git tree. It rejects modified files, extra files and symlinks. The manifest records the Git revision. Every commit has its own digest, even if the manifests are unchanged. The check reconstructs the layout byte-for-byte and verifies all blobs. Do not commit this directory. Any new head requires a fresh check and approval.

### Separate publication approval

David must authorize publication of that **specific commit and digest** to `ghcr.io/rawkode-academy/rawkode-academy/cloud-platform` for anonymous pull. The checkout and CI never receive a package write token. Transfer only the verified layout and approved digest to a trusted publisher outside the checkout. Use a preinstalled ORAS 1.3.0 and existing scoped package credentials from a credential helper. Keep production credentials off this host. If visibility would have to change, stop for separate approval. No workflow in this draft publishes the package.

Only after publication approval, set `layout` to the transferred directory and `PLATFORM_DIGEST` to the independently approved digest. This operation writes the package by digest with no tag update.

```sh
set -eu
repo=ghcr.io/rawkode-academy/rawkode-academy/cloud-platform
printf '%s\n' "$PLATFORM_DIGEST" | grep -Exq '[a-f0-9]{64}'
printf '%s  %s\n' "$PLATFORM_DIGEST" "$layout/blobs/sha256/$PLATFORM_DIGEST" | sha256sum --check
oras cp --from-oci-layout "$layout@sha256:$PLATFORM_DIGEST" "$repo@sha256:$PLATFORM_DIGEST"
```

If the registry refuses digest-only publication or the digest cannot be read anonymously, stop. Do not substitute a mutable tag. From the reviewed checkout on the provisioning host, without publisher credentials, verify the registry copy with pinned Flux 2.10.2 and kubectl.

```sh
bash projects/rawkode.cloud/ops/verify-bundle.sh "$PLATFORM_DIGEST"
```

The apply guard repeats this check. Flux pulls by digest with an empty home. The files must match `gitops/` exactly and contain observer RBAC. A stale revision, inaccessible registry or content mismatch blocks all provider writes.

## One-time setup

1. Use one isolated provisioning host with durable storage and an independent recovery route. Verify the private subnet `10.77.0.0/24`, external first-boot ACLs for both IP families, DHCP/VLAN delivery, SSH access to rescue and outbound registry access. Close the public Kubernetes and Talos APIs before boot. Allow Talos 50000 only from recovery. The gateway may reach the private API at `10.77.0.11:6443`. Review the [network and commissioning checks](README.md#approve-private-access-before-commissioning).
2. Use the repository's Nix runtime and Cuenv 0.92.1 with CUE 0.18.0, Go 1.27, scw 2.69.0, talosctl v1.13.14, kubectl v1.36.0, Helm v3.19.0, Flux 2.10.2, OpenSSH, jq, Python 3, zstd, curl, gzip, tar, OpenSSL, GNU diffutils and GNU coreutils. [Talos 1.13 community support has ended](https://docs.siderolabs.com/talos/v1.14/getting-started/support-matrix). Verify support before production use. Use a trusted checkout and run

```sh
cuenv sync -A
(cd projects/rawkode.cloud && cuenv task build-provider)
cp -n projects/rawkode.cloud/model/site.cue.example projects/rawkode.cloud/model/site.cue
```

3. Fill in `model/site.cue` on that host. Use the Scaleway organization UUID that owns the project. Cuenv supplies both required CLI defaults, so no `scw init` credential file is needed. Confirm the monthly `EM-A610R-NVMe` offer UUID, private-network option, fees and stock with Scaleway. Set `optionID` to the exact network option UUID even if included. Select `optionMode` as `paid` or `included`. Set `maxMonthlyCents` to the combined monthly server and network ceiling **per machine** and `maxSetupCents` to the setup ceiling **per machine**, in integer EUR cents. Budget for three times both amounts plus applicable taxes and separately billed usage. Only a one-month commitment is supported. The adapter checks full catalog rates without discounts immediately before each order. Missing prices or fees, unknown currency or term, and a nonzero included-option price block the POST. These are client-side catalog checks. Scaleway does not provide this request with an atomic price lock. Verify the ongoing subscription and cancellation terms independently. Verify the exact published `ghcr.io/rawkode-academy/rawkode-academy/cloud-platform` manifest digest includes the observer RBAC. A branch commit is not an OCI digest. Copy `PLATFORM_DIGEST` into `platformDigest`. Both SHA-256 fields omit the prefix. Verify the gateway Ed25519 host key via the independent console. Keep `orders.cue` and `commission.cue` empty. The combined graph retains the existing `infrastructure-rawkode-cloud` R2 identity. Stop before applying if the older lifecycle project or another controller has managed this fleet. Never silently move or duplicate state.
4. Supply `INFISICAL_CLIENT_ID` and `INFISICAL_CLIENT_SECRET` via your secret manager. Cuenv reads the existing R2 state credentials and `SCW_ACCESS_KEY` / `SCW_SECRET_KEY` in the production Infisical project. Under the home directory of the sole authorized account, provision `.local/state/rawkode-cloud` with mode 0700 and protected backups. Initialize it only after reconciling existing orders and state. Its `authority` file contains the public Scaleway project UUID `6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436`. Mount the original `talos-secrets.yaml` in this directory. Use regular 0600 files. For a new cluster generate the bundle once with `talosctl gen secrets` and protect an independent backup. Use that same bundle for recovery. Obtain only the public CA hash with

```sh
ledger="$HOME/.local/state/rawkode-cloud"
cue export yaml: "$ledger/talos-secrets.yaml" | jq -er .certs.os.crt |
  base64 -d | openssl x509 -outform DER | sha256sum
```

5. Use a dedicated, externally isolated x86-64 Linux systemd gateway host with root SSH over the management route, Bash, curl, OpenSSL, jq, tar, iproute2 (`ss`), CA certificates and useradd. Put the dedicated SSH private key at `~/.ssh/rawkode-warpgate` (0600) on the provisioning host. Reserve `access.rawkode.cloud` and provide a publicly trusted TLS chain. The host's secret manager must populate `/run/rawkode-cloud/` with root-owned regular 0600 files before setup and on every boot. Use `tls.crt`, `tls.key`, `academy-secret` (the confidential Academy web client binding), `admin-password` (initial break-glass password) and `encryption-key` (base64 of 32 random bytes). The web secret and admin password must each be at least 32 characters. Keep the database, credentials and encryption-key backups independently protected. The service uses a dedicated account, encrypted credential storage and runtime-only config.
6. Before confirming, verify there are no outstanding recovery records. The operator may also run `cuenv infra plan`. Do not use `--env` or a separate state identity.

## Before any provider writes

From `infrastructure/rawkode-cloud` the apply-scoped `RAWKODE_FLEET_GUARD` reads both Cuenv tenants using `state list` and `state pull` without logging the payload. A missing inventory, legacy writer, other environment, unrecognized resource, unresolved operation, ownership mismatch or orphan order intent stops the apply. The previous split lifecycle controller is read-only. An older network-only deployment needs independent reconciliation before migration. Never clear state or the journal to force acceptance.

From `infrastructure/rawkode-cloud` run the following checks before confirming any purchase. The first checks local inputs only, even before publication. It checks credential presence and file permissions without authenticating. The second reads both state tenants and verifies the anonymously pulled bundle. Neither check requests provider changes. The live fleet, gateway and catalog checks still run as part of the apply.

```sh
python3 -I ../../projects/rawkode.cloud/ops/guard.py --local
python3 -I ../../projects/rawkode.cloud/ops/guard.py
```

Protect both tenants from concurrent writers. Cuenv locks the active tenant only. The network, IPAM, Infisical and order resources depend on a live check of the dedicated project and zone. Every server there must match a protected allocation receipt. A foreign machine, wrong host pin or non-loopback listener stops commissioning. Keep external ACLs in force. Checks of host sockets cannot detect upstream forwarding or NAT.

## During the same apply

Two approvals depend on facts available **only after allocation**. Monitor the commissioning directory from a second terminal. Each approval waits up to 15 minutes after its proposal appears. Supply the exact approved files atomically, with mode 0600. If a wait expires, verify state and resume with the same `cuenv infra apply`.

- For each newly allocated UUID, verify its rescue SSH host key independently and add the trusted entry to `~/.ssh/rawkode-rescue-known-hosts`. Use a dedicated default SSH identity for rescue. Cuenv checks the attached IP reservation, discovers the boot disk serial via pinned SSH and fetches the image. Verify all three UUIDs, blank disk serials, VLANs, schematic IDs, raw image digests and explicit `install-<UUID>-<serial>` confirmations in `disks.review.json`. Only after approving every write, rename it to `disks.json`. The provider independently rejects mounts, signatures and partitions and verifies the written bytes.
- After reboot, check each slot, address and **latest** `server certificate issued` fingerprint via the independently authenticated hardware console. Fill the blanks in `peers.review.json` with distinct standard base64 SHA-256 SPKI fingerprints including the final `=`. Confirm all three server IDs before renaming it to `peers.json`. A maintenance connection alone cannot establish identity. Cuenv pins each TLS peer before sending configuration. Keep both approvals and the journal for subsequent reads.
- As soon as the restricted Infisical workload identity exists, have the secret manager deliver its `eso-client-id` and `eso-client-secret` as regular 0600 files in the same directory. They must be available for platform reconciliation. Never put these values in CUE or state. Increment `credentialGeneration` for a reviewed rotation.

The final resource verifies the applied Flux revision, copies only public config and the public cluster CA over pinned SSH, installs checksum-pinned Warpgate v0.32.0 as `rawkode-warpgate.service` and reconciles its role and target. It checks both TLS listeners and the backend plan. Complete the [Academy and Vault commissioning gates](README.md#external-gateway-and-identity) before opening ingress or granting the observer role. The service listens only on `127.0.0.1:443` and `127.0.0.1:8443`. Commission through a controlled private test path and verify externally that ingress is closed on IPv4 and IPv6. Once all gates pass, separately approve a TLS-passthrough front end that forwards both ports through an isolated route to their loopback backends. Run forwarding on separate local ports, outside this graph. Never expose the admin console. Roll back by closing the front end. The managed sockets must stay on loopback.

## Recovery

Keep the same checkout, backend, ledger, credentials and hardware. Never reset or replace an order intent. An ambiguous POST must be matched by the original random tag and exact stable UUID, project, option and attachment. [Import and recovery](LIFECYCLE.md#interruption-and-adoption) describes the procedure. In the combined graph, use the actual regional network and IPAM IDs from state in the public import JSON, not unresolved CUE output descriptors. A missing disk receipt, wrong image or changed approval stops the apply. Investigate independently before any recovery. Do not repeat writes or bootstrap a partial quorum.
