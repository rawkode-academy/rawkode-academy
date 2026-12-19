# Rawkode Cloud operations

Use the Go CLI `rkc` for provisioning, maintenance and login. Everyday access goes through **external Warpgate v0.32.0** with Academy OIDC. Kubernetes sees one read-only service account. Only the isolated operator host can reach the Talos API. No daily user needs a private route, cluster CA or Infisical access.

From `projects/rawkode.cloud` on the isolated recovery host, use **`rkc cluster create -e production`** for all three control planes. Complete the [operator prerequisites](#operator-prerequisites-before-spending-money) first. Add `--plan` for a read-only check. Keep the external gateway closed until [commissioning](#commission-the-external-gateway).

## Identity rollout on merge

A push to main changing Identity migrations or source triggers the existing [Identity production workflow](../../.github/workflows/rawkode-academy-identity-default.yml). Its [default pipeline](../rawkode.academy/identity/env.cue) applies all pending remote D1 migrations with `wrangler d1 migrations apply identity --remote` before `wrangler deploy`. This includes 0031 and 0032 for the public and confidential clients. The GitHub production environment had no required reviewers at review time. A missing Worker secret disables confidential login while migrations and deployment can still run. A later deployment can also apply pending migrations.

The two migrations target only the new Cloud clients. Existing Academy, Klustered and legacy Teleport registrations remain unchanged. The Identity operator supplies `RAWKODE_CLOUD_WARPGATE_SECRET` independently to the Worker and gateway. Check the migration and deployment results separately, then verify existing sign-ins after rollout. The Flux release below requires separate approval.

## Build and check

Run from the repository root with Go 1.27, the repository's pinned cuenv for generated configuration, kubectl, talosctl v1.13.14, jq, OpenSSL and Warpgate v0.32.0. CI verifies Linux binary hashes and runs the Academy tests with Bun 1.4.5.

```sh
cuenv sync -A
cd projects/rawkode.cloud
mkdir -p .tmp
go build -mod=readonly -o .tmp/rkc .
export PATH="$PWD/.tmp:$PATH"
rkc cluster status --config clusters/production.yaml
TALOSCTL_VALIDATE="$(command -v talosctl)" go test -mod=readonly ./...
go vet -mod=readonly ./...
bash tests/access.sh .tmp/rkc
```

Status without `--live` shows desired inventory only. These checks use no production credentials, orders, remote deployment or real sign-in. They validate three control-plane renders, a worker, private access rules, the rendered Flux role, CLI refusals and two offline gateway reconciliations against temporary SQLite. The Academy suite tests D1 migrations and the pinned Better Auth token handler with in-memory codes.

## Everyday access from a fresh laptop

Install the reviewed `rkc` binary, kubectl and [kubelogin](https://github.com/int128/kubelogin) as `kubectl oidc-login`. Use a browser on this device and unlock its OS keyring. Ask the operator to verify your immutable Academy subject, link the account and approve the observer role. A new sign-in grants nothing.

```sh
kubectl oidc-login get-token --help
export KUBECONFIG="$HOME/.kube/rawkode-cloud-production"
rkc cluster kubeconfig --output "$KUBECONFIG"
kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}{"\n"}'
kubectl auth whoami
kubectl get pods -A
```

Verify `https://access.rawkode.cloud:8443/rawkode-cloud-production` before signing in. The browser uses the public `rawkode-cloud-kubectl` client, S256 PKCE and exactly `http://127.0.0.1:18000/`. Keep TCP 18000 free. The profile uses OS trust, contains no credentials and refuses overwrite. Use the generated 0600 file. Warpgate v0.32.0's UI download skips certificate verification and omits the required callback and PKCE flags. To log out, clear the plugin cache with `kubectl oidc-login clean` and end Academy and Warpgate sessions.

Expect `system:serviceaccount:warpgate-access:observer`. Each of these checks must return **no**. Additional bindings in an existing cluster can change effective permissions.

```sh
kubectl auth can-i get secrets -A
kubectl auth can-i list secrets -A
kubectl auth can-i patch deployments.apps -n default
kubectl auth can-i create pods -n default
kubectl auth can-i create pods --subresource=exec -n default
kubectl auth can-i create pods --subresource=portforward -n default
kubectl auth can-i create serviceaccounts --subresource=token -n warpgate-access
kubectl auth can-i impersonate users
```

## Approve and verify the Flux release

The production profile already pins the bundle for main `2f3030601ea4c5a904e9bca057d5f13436499237`. [The release job](https://github.com/rawkode-academy/rawkode-academy/actions/runs/50499698466) pushed it before its local pull failed. Independent pulls by tag and digest matched all three GitOps files. Verify that same digest from the intended network. No new publication is needed for this CLI change.

For future releases, PR and main push runs validate only. Only an approved manual dispatch on main can publish. Review the exact current main commit, workflow and `projects/rawkode.cloud/gitops` tree. On the trusted publisher with the approved GitHub CLI account, use the full reviewed SHA. Dispatching with publication enabled **writes to GHCR**.

```sh
repo=rawkode-academy/rawkode-academy
: "${REVIEWED_SHA:?Set the approved 40-character main SHA}"
test "$(gh api "repos/$repo/commits/main" --jq .sha)" = "$REVIEWED_SHA" &&
  gh workflow run rawkode-cloud.yml --repo "$repo" --ref main \
    -f publish=true -f reviewed_sha="$REVIEWED_SHA"
```

Check the dispatch run's SHA and both validation and publish jobs. A stale SHA, another ref or a rerun cannot publish. The release job uses Flux v2.10.2, tags only the commit, pulls by the returned manifest digest and compares the extracted tree. It reports the verified digest in its summary. On error, inspect existing tags and digests before considering another approved dispatch. Do not change package visibility.

Independently verify using a clean checkout of the reviewed SHA and the same Flux version on the intended network with the intended registry access. For the pinned release, set `REVIEWED_SHA` to the GitOps commit above and `DIGEST` to `flux.ociDigest` from the production profile. Run the following check at the repository root on that GitOps commit.

```sh
(
  set -eu
  test "$(git rev-parse HEAD)" = "${REVIEWED_SHA:?}"
  test -z "$(git status --porcelain -- projects/rawkode.cloud/gitops)"
  printf '%s\n' "${DIGEST:?}" | grep -Ex 'sha256:[0-9a-f]{64}'
  out=$(mktemp -d)
  flux pull artifact "oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform@$DIGEST" --output "$out"
  diff -r --no-dereference projects/rawkode.cloud/gitops "$out"
)
```

Require an exact match including the observer role. Only then set `flux.ociDigest` in the protected operator checkout.

## Operator prerequisites before spending money

1. Verify the actual Scaleway project, billing, existing servers, any old state and credentials, EM-A610R-NVMe offer, monthly commitment, installation and networking fees. Use one operator. These commands install Ubuntu, pivot to Talos, wipe the OS disk and clear data-disk signatures. Confirm both device names and use empty machines only. Check vendor support for the pinned versions before rollout.
2. Establish the private route first. In Paris verify the `production` VPC, DHCP-enabled `production-private` network, dedicated subnet and **three pre-reserved IPAM addresses** matching `clusters/production.yaml`. The gateway target and first control plane use `10.77.0.11`. Confirm no overlapping pod or service networks. Verify the actual interface name (initially `eno1`) on both Ubuntu and Talos. The CLI checks availability of the requested reservation before each paid create and checks the resulting VLAN and address before the pivot.
3. In a protected operator checkout, edit `clusters/production.yaml`. Set `cluster.gatewayIP` to the approved private source IPv4 of the external Warpgate host and `cluster.recoveryIP` to the distinct private source of the isolated provisioning host, as seen by the machines. Neither is the subnet router or a control-plane IP. Reserve the gateway address before ordering even if the service will be installed later. Reserve the sources outside member, pod and service allocations. Enforce anti-spoofing and independent routing. The checked-in empty values deliberately block provisioning. Keep credentials outside this file.
4. **Before first boot**, enforce external IPv4 and IPv6 isolation on public and private interfaces. Only the recovery host may reach maintenance. Prove the gateway and other peers cannot. The host firewall becomes effective after machine configuration. Obtain independently verified console access to each machine before ordering. At each prompt compare the name and server UUID and enter the console's base64 SHA-256 SPKI fingerprint. Never copy it from the network probe. The gRPC client checks the pin on each TLS connection before sending PKI.
5. Obtain the separately approved Flux bundle from the main release workflow. Verify the reviewed commit and contents, including `gitops/academy.yaml`, and test a clean pull from the intended network. Set `flux.ociDigest` to its immutable OCI manifest digest (`sha256:` plus 64 lowercase hex digits). Flux pins this digest. The CLI checks the source and applied revision and observed generations. A public pull currently requires anonymous registry read access. A private registry would need separately configured Flux authentication. No package is published by PR validation.
6. On the recovery host, supply privileged `INFISICAL_CLIENT_ID` and `INFISICAL_CLIENT_SECRET` through a secret manager. Verify `SCW_ACCESS_KEY` and `SCW_SECRET_KEY` under `/projects/rawkode-cloud` in production. Review old Talos material before bootstrap. Restrict the External Secrets identity and the `kubernetes` tag to workload secrets. Keep provider, recovery, gateway and signing credentials outside workload reach. Retain an encrypted offline copy of the Talos bundle and credentials.

### Order approval and recovery

Use one isolated provisioning host and account, a persistent local filesystem supporting exclusive creation and file and directory sync, and one dedicated Scaleway project and zone. Before the first order verify empty provider inventory and the absence of any prior order journal, including archived or legacy state. Have the operator establish **once** a private `~/.local/state/rawkode-cloud` directory (0700) containing a regular `authority` file (0600) with the approved Scaleway project UUID. Back up that directory. A lost host, missing ledger or project mismatch requires recovery from verified evidence. Never initialize a second authority or clear records to unblock a retry.

Only on the approved host after confirming a genuinely new, empty project and no old state, initialize the journal once. This example uses the project UUID in the production profile. It refuses an existing journal.

```sh
(
  set -eu
  umask 077
  mkdir -p "$HOME/.local/state"
  journal="$HOME/.local/state/rawkode-cloud"
  mkdir "$journal"
  printf '%s\n' 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 > "$journal/authority"
  sync
)
```

Set each pool's `orderApproval` fields in the protected checkout from a reviewed current Scaleway quote.

- Use the exact monthly offer UUID for the named model and zone, exact private network option UUID, `optionMode` of `included` (enabled and free) or `paid` (manageable and explicitly added), and `commitment: one_month`. Review renewal terms separately.
- Set `maxMonthlyCents` for the full server and private network monthly price combined, and `maxSetupCents` for the full setup fee. Both are **per server**, in integer EUR cents, before any assumed discount. Explicit zero setup requires a confirmed free setup. Check taxes, other provider charges and the three-node total separately. The cap checks the fresh catalog quote before the request. Scaleway does not accept a binding maximum price on this API.
- Set `sshKeyID` to one active, dedicated Scaleway IAM SSH key UUID in this project. Verify its owner and fingerprint independently. Only that identity is passed to the Ubuntu install. A missing, disabled, ambiguous or foreign key blocks purchase. Keep the private key outside the checkout. Confirm temporary OS access ends at the pivot.

`rkc` checks the dedicated fleet against saved receipts and records a unique correlation tag, approved costs, network reservation and slot in `pending.json` before a single allocation request. It syncs `order-<server-name>.json` with the returned provider UUID before attachment or installation. The pending record is cleared only after the provider accepts the install request. The receipt remains. This records order progress only, with no proof that Talos is healthy.

**After an interruption, stop all orders.** Preserve the journal and get authoritative provider inventory and billing records, including in-flight requests. Match the exact project, zone, correlation tag, UUID, offer, commitment, option, IPAM allocation and installation state. A listing with no match does not settle an unknown request. For a confirmed purchase reconcile the receipt and actual install stage with a second operator. Never replay a disk write or use another create to resolve an uncertain purchase. If Scaleway confirms no allocation and no outstanding request, preserve an audited copy of the pending intent before an independently approved recovery and fresh order. Any uncertainty, old state, conflicting records or missing evidence requires manual review. The CLI has no reset or automatic import.

### Node firewall

The first applied configuration defaults to blocked ingress. Each custom rule uses individual /32 addresses. Preserve upstream filtering even after enrollment.

| Destination | Approved sources |
| --- | --- |
| Kubernetes TCP 6443 | Gateway, recovery and cluster members |
| Talos TCP 50000 | Recovery only |
| etcd TCP 2379 and 2380 | Control planes only |
| Trust and kubelet TCP 50001 and 10250 | Members only |
| Cilium TCP 4240 and 4244, VXLAN UDP 8472 | Members only |

## Create the production cluster

Run from `projects/rawkode.cloud` with the built CLI on PATH. The optional read-only check lists missing local inputs together. Once configured it reads Infisical, the Scaleway project, VPC, DHCP network, reservations, offer, billing, SSH key, Ubuntu support and order journal. For existing machines it also requires authenticated access to Talos and Kubernetes.

```sh
rkc cluster create -e production --plan
```

For the full operation use one command in a trusted terminal.

```sh
rkc cluster create -e production
```

Review the project, addresses, devices, SSH key identity, exact offer, per-machine prices, setup fees and total before typing the displayed phrase. On an empty fleet this is `order 3 for production`. **Approval authorizes billable orders and wipes both configured disks on new servers.** Type nothing if the quote or isolation differs from the reviewed plan. The CLI requires a terminal, locks the existing journal authority and rechecks each quote and reservation immediately before ordering. Provider stock can change between purchases.

The CLI sends only extensions and VLAN boot arguments to Image Factory. For **each** new server, match its UUID and name to the independently verified console and supply the displayed SPKI fingerprint at the prompt. The first node bootstraps etcd, Cilium, Flux and External Secrets. Subsequent nodes join with the saved cluster identity. Before continuing, the command requires matching receipts and private attachments, agreement on healthy voters and leader, a responsive private API, exact Ready control planes, a Ready Cilium agent per member, Cilium health, the pinned Flux revision and the External Secrets controller and store.

Expect `3/3 control planes verified`. A second healthy run verifies all three and makes no orders or changes. After a clean stop between members, rerun the same command to verify the contiguous healthy members and approve only the remaining orders. A pending intent, partial installation, unverified member or ambiguous bootstrap stops the run. Follow [order recovery](#order-approval-and-recovery) before proceeding. The CLI never retries an uncertain bootstrap or reinstalls an existing member. Keep the legacy single-machine `--confirm-order` commands for explicitly reviewed maintenance only.

Take a snapshot and check ingress restrictions, observer permissions and failover. A one- or two-member etcd cluster tolerates no voter loss. The three schedulable control planes share fr-par-1. A redundant API endpoint, monitoring, storage and backups are required before live workloads. Mayastor stays disabled. No public routes are enabled here.

## Commission the external gateway

Use a dedicated Linux x86_64 systemd host with the approved gateway IP, a verified SSH host key and no existing Warpgate installation. Keep both listeners on loopback. The HTTPS portal on 443 also serves management routes and must stay private. Install the standard CA bundle, Bash, OpenSSL, jq, curl, iproute2, coreutils and user management tools. Reserve `access.rawkode.cloud` with a publicly trusted certificate. The private upstream must have a valid IP SAN for `10.77.0.11`. This single upstream is an access availability limit. Failure of the first node can interrupt daily access while the remaining etcd voters are healthy. Prove independent recovery to another member.

From the isolated recovery host, export **only** the public Kubernetes CA. Verify its fingerprint out of band. From `projects/rawkode.cloud` run the following commands.

```sh
rkc cluster exec --cluster production
# In the temporary recovery shell
umask 077
kubectl config view --raw --minify -o jsonpath='{.clusters[0].cluster.certificate-authority-data}' | base64 -d > .tmp/kubernetes.crt
exit
rkc cluster warpgate --ca-file .tmp/kubernetes.crt --output-dir .tmp/edge
warpgate config validate .tmp/edge/resources.yaml
```

Review and transfer only the staged directory to a root-owned private directory on the verified gateway. The command refuses an existing output directory. The host bundle contains no login secret, admin kubeconfig or private key. Do not put it in Flux.

1. Confirm the separately approved Identity rollout has applied Academy migrations 0031 and 0032 and deployed the matching Worker. Supply one high-entropy confidential web secret as Worker secret `RAWKODE_CLOUD_WARPGATE_SECRET`. The trusted web registration is disabled without it. Its D1 row stays disabled and secretless. The exact callback is `https://access.rawkode.cloud/@warpgate/api/sso/return`. Keep the legacy Teleport registration independent. Use verified private management routing and private DNS for the browser callback at the exact HTTPS hostname, preserving TLS, SNI and the callback path. Confirm the management browser can reach it while an external client cannot. Daily kubelogin uses the laptop loopback callback.
2. On the gateway, have the host secret manager supply root-owned 0600 files under `/run/rawkode-cloud/` before each service start. Provide `tls.crt` (full chain), `tls.key`, `academy-secret` (same web secret), a separate `admin-password` (at least 32 random characters) and `encryption-key` (32 random bytes in base64, stable across restarts). Protect the encryption key and database backups separately. Never put these values in arguments, logs, Git, generated profiles or persistent service configuration.
3. As root in the verified directory, run `bash warpgate-host.sh apply` and then `bash warpgate-host.sh check`. The installer checks source routing and upstream TLS, stages the checksum-pinned v0.32.0 binary and owner marker together and starts the dedicated service on **loopback only**. The service supplies the secret at runtime and disables unrelated protocols. A successful check proves local service and configuration readiness only.
4. Through the private management path, configure the external Vault backend `vault` for the single approved path. Arrange a separate constrained issuer to rotate a short-lived Kubernetes TokenRequest for `warpgate-access/observer` into `secret://vault/kv/rawkode-cloud#observer`. Keep issuance privileges away from the gateway. The target verifies upstream TLS and disables impersonation. No long-lived token Secret is created.
5. Verify discovery and JWKS at `https://id.rawkode.academy`. Only `rawkode-cloud-kubectl` is in `additional_trusted_audiences`. Warpgate also trusts its own web client audience. Protect web tokens. Link each verified Academy `sub` explicitly, then separately grant `rawkode-cloud-observer`. Automatic creation is off and both role maps are empty. Disallow alternate credentials, API tokens, certificates and tickets for those accounts.
6. Test through a restricted path before approving ingress. Only after the checks below pass, separately authorize external forwarding for the verified native Kubernetes listener on 8443 alone. Preserve TLS and the target path. Never publicly forward the web, callback or administrative listener on 443. Keep private management isolated from the recovery host. To withdraw access, close forwarding and disable the target, then revoke roles and terminate sessions.

## Gates before enabling access

- **Network** — Prove the private allowlists from the gateway, isolated recovery host, all three members, a different private client and the public Internet over IPv4 and IPv6. Confirm the gateway cannot reach Talos. Confirm 443 is externally unreachable on IPv4 and IPv6. Verify DHCP, source preservation, anti-spoofing, etcd and node health. From a regular Pod on each member, verify DNS, TLS and an authorized read through `https://kubernetes.default.svc` with Cilium active. If unreachable, inspect routing and source translation. Keep the private /32 allowlists intact.
- **Legacy access** — Rebuild images from the new schematic. On existing installations explicitly remove the old extension configuration, overlay rules and direct API-server OIDC flags on every node, then verify the reconciled binding has no Academy user. Omission from a patch may leave existing configuration intact. Revoke old enrollment credentials and peer access. Prove direct Academy tokens and old profiles no longer work.
- **Academy exchanges** — Exercise the pinned Academy build (Better Auth 1.6.13) through its authorization and token endpoints with a fresh code per attempt. The public client must succeed with the exact loopback, S256, matching verifier and no secret. Reject absent or plain PKCE, duplicate parameters, altered redirects and missing or incorrect verifiers. The web client must succeed with its exact callback and correct secret, and fail with a missing or wrong secret even with valid PKCE. Record outcomes without codes, tokens or secrets.
- **Gateway authorization** — Repeat the laptop checks with assigned and unassigned accounts. Deny an unlinked subject, a linked account without the role, unrelated audiences (including Teleport), wrong issuer and expired tokens. Test bad certificates on both hops and confirm no impersonation. Check actual kubectl operations in a disposable namespace.
- **Vault and rotation** — Warpgate [stores Vault authentication in its database](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-db-entities/src/SecretBackend.rs). Restrict database and backup access, verify encryption at rest and rehearse credential rotation. Require verified Vault TLS, a nonempty path allowlist and least-privilege Vault policy. Verify the TokenRequest issuer can mint only for the observer. Check the issued audience and expiry, then prove requests for another account, a different audience or an excessive lifetime cannot yield out-of-policy credentials. Verify the gateway cannot mint tokens. Rotate before expiry under load and prove refresh and expiry behavior. The [upstream client cache](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-protocol-kubernetes/src/server/mod.rs) can reuse a client carrying the previous token for up to five minutes, independently of user authorization.
- **Role removal** — Warpgate can reuse [correlated authorization](https://github.com/warp-tech/warpgate/blob/v0.32.0/warpgate-protocol-kubernetes/src/correlator.rs) after a role is removed. `kubernetes.session_max_age: 5m` limits reuse from session creation. It does not guarantee an existing watch closes within five minutes. Start a watch, remove only the role and time two outcomes separately while a second operator generates test events. Record when new requests from the same client first stay denied and when the original watch stops delivering events. Distinguish a watch reconnect from the original stream. Test account disablement, explicit session termination and gateway restart separately. Block rollout until both timings meet the approved limits.
- **Audit** — Correlate the Warpgate subject, account, session, time, target, verb and path with API audit events for the shared service account. Verify redaction and retention, including failed requests. Block rollout if attribution cannot be demonstrated.
- **Independent recovery** — With Academy, Warpgate and its secret backend unavailable, use the isolated host and offline Talos bundle. Prove authenticated Talos access, emergency Kubernetes administration, snapshot restore and endpoint failover. Use the retained credentials with trusted local tools and an approved surviving private endpoint. Never reopen public or overlay access.

## Recovery and upgrades

Use `rkc cluster exec --cluster production` for elevated work. It fetches Talos credentials from Infisical and creates temporary admin files. Exiting deletes the files but cannot revoke copied credentials. Persistent recovery export requires explicit `rkc cluster access --cluster production --break-glass` and writes separate `rawkode-recovery` files under `~/.talos` and `~/.kube`. Keep encrypted offline copies of the cluster secrets and Talos credentials with a tested private access path independent of Academy, Warpgate, Vault and Infisical. Check `talosctl etcd members`, `talosctl etcd status`, `kubectl get nodes -o wide`, `kubectl get clustersecretstores` and `flux get all -A` using the intended node.

```sh
umask 077
rkc etcd snapshot --cluster production --output "production-$(date -u +%Y%m%dT%H%M%SZ).db"
```

The snapshot contains secrets in plaintext. Encrypt it immediately on a protected volume, store it off-site with retention, automate the schedule and verify restore in an isolated environment. Back up application data separately. The restore command streams recovery data to Talos and requires --confirm-restore. Follow the [Talos recovery procedure](https://docs.siderolabs.com/talos/v1.13/build-and-extend-talos/cluster-operations-and-maintenance/disaster-recovery) for the bootstrap and quorum steps. Never restore over a healthy cluster.

Review version changes and capture a snapshot before upgrades. Both upgrade commands require --node on private clusters. Verify all three members, Ready nodes and reconciliation again before touching another node. The API flags use the Talos 1.13 machine contract. Revalidate the renderer before a minor version upgrade. Private control-plane removal is blocked because the legacy removal path has no drain or etcd coordination. Cluster deletion still destroys the fleet after explicit confirmation.

For a faulty platform release, revert the source change and promote the previous validated commit from main. If necessary suspend the bootstrap Kustomization with an operator credential, pin its OCIRepository to the last known good digest, then resume reconciliation and verify health. Keep gateway ingress closed until authorization and attribution have been checked again.
