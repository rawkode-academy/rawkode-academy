# Run on Scaleway

The production project is `infrastructure/rawkode-cloud`. From the repository root, after the one-time setup below, run

```sh
cd infrastructure/rawkode-cloud
cuenv infra apply
```

**This can buy three monthly Elastic Metal servers in fr-par-1 and write their boot disks.** Use the interactive confirmation. Check the plan for 25 resources on a brand-new deployment, including three `cloud_order` entries, six installation and machine resources and `cloud_warpgate.warpgate`. Stop on unexpected replacements or deletes. If there are only eight resources, the production inventory is missing. An unchanged plan should follow a successful apply.

One Cuenv graph owns networking, IPAM, protected orders, workload identity, Talos, etcd, Gateway API, Cilium, Flux, External Secrets and the external Warpgate service. The gateway runs on a **separately supplied Linux host**. This graph does not buy a fourth server, create DNS, issue public certificates, deploy Academy or grant anyone access. Keep the gateway externally closed until commissioning.

## One-time setup

1. Use one isolated provisioning host with durable storage and an independent recovery route. Verify the private subnet `10.77.0.0/24`, external first-boot ACLs for both IP families, DHCP/VLAN delivery, SSH access to rescue and outbound registry access. Close the public Kubernetes and Talos APIs before boot. Allow Talos 50000 only from recovery. The gateway may reach the private API at `10.77.0.11:6443`. Review the [network and commissioning checks](README.md#approve-private-access-before-commissioning).
2. Use the repository's Nix runtime and Cuenv 0.92.1 with CUE 0.18.0, Go 1.27, scw 2.69.0, talosctl v1.13.14, kubectl v1.36.0, Helm v3.19.0, Flux 2.10.2, OpenSSH, jq, Python 3, zstd, curl, gzip, tar, OpenSSL and GNU coreutils. [Talos 1.13 community support has ended](https://docs.siderolabs.com/talos/v1.14/getting-started/support-matrix). Verify support before production use. Use a trusted checkout and run

```sh
cuenv sync -A
(cd projects/rawkode.cloud && cuenv task build-provider)
cp -n projects/rawkode.cloud/model/site.cue.example projects/rawkode.cloud/model/site.cue
```

3. Fill in `model/site.cue` on that host. Use the Scaleway organization UUID that owns the project. Cuenv supplies both required CLI defaults, so no `scw init` credential file is needed. Confirm the monthly `EM-A610R-NVMe` offer UUID, private-network option, fees and stock with Scaleway. Use `included` only for an included option. Verify the exact published `ghcr.io/rawkode-academy/rawkode-academy/cloud-platform` manifest digest includes the observer RBAC. A branch commit is not an OCI digest. Both SHA-256 fields omit the prefix. Verify the gateway Ed25519 host key via the independent console. Keep `orders.cue` and `commission.cue` empty. The combined graph retains the existing `infrastructure-rawkode-cloud` R2 identity. Stop before applying if the older lifecycle project or another controller has managed this fleet. Never silently move or duplicate state.
4. Supply `INFISICAL_CLIENT_ID` and `INFISICAL_CLIENT_SECRET` via your secret manager. Cuenv reads the existing R2 state credentials and `SCW_ACCESS_KEY` / `SCW_SECRET_KEY` in the production Infisical project. Under the home directory of the sole authorized account, provision `.local/state/rawkode-cloud` with mode 0700 and protected backups. Initialize it only after reconciling existing orders and state. Its `authority` file contains the public Scaleway project UUID `6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436`. Mount the original `talos-secrets.yaml` in this directory. Use regular 0600 files. For a new cluster generate the bundle once with `talosctl gen secrets` and protect an independent backup. Use that same bundle for recovery. Obtain only the public CA hash with

```sh
ledger="$HOME/.local/state/rawkode-cloud"
cue export yaml: "$ledger/talos-secrets.yaml" | jq -er .certs.os.crt |
  base64 -d | openssl x509 -outform DER | sha256sum
```

5. Use a dedicated, externally isolated x86-64 Linux systemd gateway host with root SSH over the management route, Bash, curl, OpenSSL, jq, tar, CA certificates and useradd. Put the dedicated SSH private key at `~/.ssh/rawkode-warpgate` (0600) on the provisioning host. Reserve `access.rawkode.cloud` and provide a publicly trusted TLS chain. The host's secret manager must populate `/run/rawkode-cloud/` with root-owned regular 0600 files before setup and on every boot. Use `tls.crt`, `tls.key`, `academy-secret` (the confidential Academy web client binding), `admin-password` (initial break-glass password) and `encryption-key` (base64 of 32 random bytes). The web secret and admin password must each be at least 32 characters. Keep the database, credentials and encryption-key backups independently protected. The service uses a dedicated account, encrypted credential storage and runtime-only config.
6. Before confirming, verify there are no outstanding recovery records. The operator may also run `cuenv infra plan`. Do not use `--env` or a separate state identity.

## During the same apply

Two approvals depend on facts available **only after allocation**. Monitor the commissioning directory from a second terminal. Each approval waits up to 15 minutes after its proposal appears. Supply the exact approved files atomically, with mode 0600. If a wait expires, verify state and resume with the same `cuenv infra apply`.

- For each newly allocated UUID, verify its rescue SSH host key independently and add the trusted entry to `~/.ssh/rawkode-rescue-known-hosts`. Use a dedicated default SSH identity for rescue. Cuenv checks the attached IP reservation, discovers the boot disk serial via pinned SSH and fetches the image. Verify all three UUIDs, blank disk serials, VLANs, schematic IDs, raw image digests and explicit `install-<UUID>-<serial>` confirmations in `disks.review.json`. Only after approving every write, rename it to `disks.json`. The provider independently rejects mounts, signatures and partitions and verifies the written bytes.
- After reboot, check each slot, address and **latest** `server certificate issued` fingerprint via the independently authenticated hardware console. Fill the blanks in `peers.review.json` with distinct standard base64 SHA-256 SPKI fingerprints including the final `=`. Confirm all three server IDs before renaming it to `peers.json`. A maintenance connection alone cannot establish identity. Cuenv pins each TLS peer before sending configuration. Keep both approvals and the journal for subsequent reads.
- As soon as the restricted Infisical workload identity exists, have the secret manager deliver its `eso-client-id` and `eso-client-secret` as regular 0600 files in the same directory. They must be available for platform reconciliation. Never put these values in CUE or state. Increment `credentialGeneration` for a reviewed rotation.

The final resource verifies the applied Flux revision, copies only public config and the public cluster CA over pinned SSH, installs checksum-pinned Warpgate v0.32.0 as `rawkode-warpgate.service` and reconciles its role and target. It checks both TLS listeners and the backend plan. Complete the [Academy and Vault commissioning gates](README.md#external-gateway-and-identity) before opening ingress or granting the observer role. A running service alone does not establish a successful human login.

## Recovery

Keep the same checkout, backend, ledger, credentials and hardware. Never reset or replace an order intent. An ambiguous POST must be matched by the original random tag and exact stable UUID, project, option and attachment. [Import and recovery](LIFECYCLE.md#interruption-and-adoption) describes the procedure. In the combined graph, use the actual regional network and IPAM IDs from state in the public import JSON, not unresolved CUE output descriptors. A missing disk receipt, wrong image or changed approval stops the apply. Investigate independently before any recovery. Do not repeat writes or bootstrap a partial quorum.
