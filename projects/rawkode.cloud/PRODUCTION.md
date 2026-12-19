# Run on Scaleway

Use the exact reviewed checkout. Cuenv applies the platform directly. No Flux installation, registry publication or merge is required. Live Scaleway, Infisical, R2, Talos, Vault and Academy commissioning are outstanding.

The production project is `infrastructure/rawkode-cloud`. From the repository root, after the one-time setup below, run

```sh
cd infrastructure/rawkode-cloud
cuenv infra apply
```

**This can buy three monthly Elastic Metal servers in fr-par-1 and write their boot disks.** Use the interactive confirmation. Check the plan for 25 resources on a brand-new deployment, including three `cloud_order` entries, six installation and machine resources and `cloud_warpgate.warpgate`. Stop on unexpected replacements or deletes. An eight-resource preview means the production inventory is missing. Apply is blocked in that case. An unchanged plan should follow a successful apply.

One Cuenv graph owns networking, IPAM, protected orders, workload identity, Talos, etcd, Gateway API, Cilium, External Secrets and the external Warpgate service. The gateway runs on a **separately supplied Linux host**. This graph does not buy a fourth server, create DNS, issue public certificates, deploy Academy or grant anyone access. Both managed listeners stay on loopback even after a restart. External access requires a separate approved ingress change.

## Platform ownership

Review [the platform inputs](render/platform.cue) at the approved commit and use a clean checkout. Confirm the full commit with `git rev-parse HEAD`. Only local `model/site.cue` supplies the production inventory. The apply guard checks the tracked CUE inputs and adapters against Git. Cuenv includes chart and image pins, settings, observer RBAC and the credential generation in the platform revision. Rotations require a reviewed generation bump and the same apply command.

Helm 3.19.0 renders the SHA-256 verified External Secrets 2.15.0 chart locally. The adapter checks all three controller images against the pinned upstream image digest. The authenticated Kubernetes API receives the manifests directly, including the store scoped to the tartan namespace and the read-only observer. The provider uses an ownership marker and detects drift on refresh. Apply repairs its managed fields. Nothing prunes previously deployed objects, so removals need separate review. There is no continuous reconciler for these manifests. The host and nodes still need access to upstream releases and image registries, including GitHub, GHCR, Talos and Cilium.

An old OCI-backed state record, Flux namespace, controller or toolkit API blocks this path. Existing platform resources without matching direct ownership also stop reconciliation. Keep the previous controller and state intact. Inventory them through isolated recovery and obtain a separately reviewed adoption procedure before any migration. Never delete a controller, strip ownership or clear state to bypass a refusal.

All three External Secrets deployments must report the current generation and exact replica counts. The store must retain its verified UID and generation, match the reviewed spec and have a recent successful controller validation after the last change. Its Ready condition alone cannot establish freshness. Keep clocks synchronized and Kubernetes events available. The credential stays in protected local files and a Kubernetes Secret. Only public revision and object metadata are used as readiness evidence. Warpgate rechecks this evidence and the actual applied manifests, including RBAC, before touching the gateway.

## One-time setup

1. Use one isolated provisioning host with durable storage and an independent recovery route. Verify the private subnet `10.77.0.0/24`, external first-boot ACLs for both IP families, DHCP/VLAN delivery, SSH access to rescue and outbound registry access. Close the public Kubernetes and Talos APIs before boot. Allow Talos 50000 only from recovery. The gateway may reach the private API at `10.77.0.11:6443`. Review the [network and commissioning checks](README.md#approve-private-access-before-commissioning).
2. Use the repository's Nix runtime and Cuenv 0.92.1 with CUE 0.18.0, Go 1.27, scw 2.69.0, talosctl v1.13.14, kubectl v1.36.0, Helm v3.19.0, OpenSSH, jq, Python 3, zstd, curl, gzip, tar, OpenSSL, GNU diffutils and GNU coreutils. [Talos 1.13 community support has ended](https://docs.siderolabs.com/talos/v1.14/getting-started/support-matrix). Verify support before production use. Use a trusted checkout and run

```sh
cuenv sync -A
(cd projects/rawkode.cloud && cuenv task build-provider)
cp -n projects/rawkode.cloud/model/site.cue.example projects/rawkode.cloud/model/site.cue
```

3. Fill in `model/site.cue` on that host. Verify that the [previous inventory](clusters/production.yaml) organization `b07462e9-1a00-43b4-a6a8-6e3004a31984` still owns the project. Use the confirmed UUID. Cuenv supplies both required CLI defaults, so no `scw init` credential file is needed. Confirm the monthly `EM-A610R-NVMe` offer UUID, private-network option, fees and stock with Scaleway. Set `optionID` to the exact network option UUID even if included. Select `optionMode` as `paid` or `included`. Set `maxMonthlyCents` to the combined monthly server and network ceiling **per machine** and `maxSetupCents` to the setup ceiling **per machine**, in integer EUR cents. Budget for three times both amounts plus applicable taxes and separately billed usage. Only a one-month commitment is supported. The adapter checks full catalog rates without discounts immediately before each order. Missing prices or fees, unknown currency or term, and a nonzero included-option price block the POST. These are client-side catalog checks. Scaleway does not provide this request with an atomic price lock. Verify the ongoing subscription and cancellation terms independently. Use lowercase hex without a prefix for the Talos CA SHA-256. Verify the gateway Ed25519 host key via the independent console. Keep `orders.cue` and `commission.cue` empty. The combined graph retains the existing `infrastructure-rawkode-cloud` R2 identity. Stop before applying if the older lifecycle project or another controller has managed this fleet. Never silently move or duplicate state.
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

From `infrastructure/rawkode-cloud` run the following checks before confirming any purchase. The first checks local inputs and source integrity offline. It checks credential presence and file permissions without authenticating. The second reads both state tenants and checks for competing controllers once the cluster exists. Neither check requests provider changes. The live fleet, gateway and catalog checks still run as part of the apply.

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

The final resource verifies the applied platform revision and current readiness, copies only public config and the public cluster CA over pinned SSH, installs checksum-pinned Warpgate v0.32.0 as `rawkode-warpgate.service` and reconciles its role and target. It checks both TLS listeners and the backend plan. Complete the [Academy and Vault commissioning gates](README.md#external-gateway-and-identity) before opening ingress or granting the observer role. The service listens only on `127.0.0.1:443` and `127.0.0.1:8443`. Commission through a controlled private test path and verify externally that ingress is closed on IPv4 and IPv6. Once all gates pass, separately approve a TLS-passthrough front end that forwards both ports through an isolated route to their loopback backends. Run forwarding on separate local ports, outside this graph. Never expose the admin console. Roll back by closing the front end. The managed sockets must stay on loopback.

## Recovery

Keep the same checkout, backend, ledger, credentials and hardware. Never reset or replace an order intent. An ambiguous POST must be matched by the original random tag and exact stable UUID, project, option and attachment. [Import and recovery](LIFECYCLE.md#interruption-and-adoption) describes the procedure. In the combined graph, use the actual regional network and IPAM IDs from state in the public import JSON, not unresolved CUE output descriptors. A missing disk receipt, wrong image or changed approval stops the apply. Investigate independently before any recovery. Do not repeat writes or bootstrap a partial quorum.
