# Replacing rkc with Cuenv infrastructure

This standalone change incorporates the infrastructure from #2103 and external access from #2110 without requiring either PR to merge. The infrastructure project declares the VPC, private network, three IP reservations, explicitly requested protected servers and three Infisical objects. The combined [production graph](PRODUCTION.md) manages Talos, platform convergence and Warpgate under that same infrastructure project. The separate lifecycle project is retained for state inspection. Apply is disabled there. The CLI sources remain intact until a replacement passes acceptance. Do not run both controllers. The provider is a separate Go module and never invokes or imports the legacy CLI.

## Ownership and coverage

| Legacy entry point | Cuenv owner and current limits |
| --- | --- |
| `cluster scaffold` and deprecated `scaffold` | [Inventory](model/production.cue), reviewed orders and [production inventory](model/site.cue.example) replace YAML generation. The initial scope is one fixed three-control-plane cluster. |
| `cluster create` initialization, network, order and wait | `infrastructure-rawkode-cloud` retains its own state and slots. The protected order address changes from `scaleway_baremetal_server.cpNN` to `cloud_order.cpNN`. Never apply a plan replacing an existing stock provider resource. That migration requires separate state review and reconciliation. Review the exact offer, billing, network, IPAM and each authorization separately. Wait for protected server identity, attached VLAN and independently verified rescue access before admitting hardware. |
| `cluster create` generation, image, install, Talos configuration and API restriction | The production graph manages `cloud_install.install_cpNN` and `cloud_machine.machine_cpNN`. The operator supplies PKI, isolation, hardware and approvals. Each install checks the exact live order, attachment, image and blank disk before writing and rebooting. Each machine applies its CUE-generated configuration only in maintenance, pins the console key, then checks the authenticated hostname, version, schematic, disk and selected active and persisted configuration. The machine revision includes both approved private sources. First-boot isolation is an external prerequisite. |
| `cluster create` bootstrap and verification | `cloud_etcd.quorum` depends on the three machines. Authenticated probes require all three services preparing and all three data directories empty to initialize. A positive read requires exactly the three private voting peers with no learner. Only cp01 can initiate bootstrap. |
| Post-bootstrap and `cluster bootstrap-secrets` | `cloud_gateway.gateway` verifies the pinned manifest SHA and uses server-side diff and apply. `cloud_cilium.cilium` checks the pinned Helm release and values, daemon set and exact Ready names and addresses. `cloud_platform.platform` applies the reviewed observer RBAC and pinned External Secrets chart directly, verifies the controller generations and waits for fresh store validation. Issue the client credential outside IaC and increment `credentialGeneration` on rotation. |
| `cluster status` and operation resume | `cuenv i plan` refreshes the managed resources. `cuenv task health` provides a separate operational check. Unknown identity or connectivity must be investigated. No automatic conversion of the old operation journal. |
| `cluster access` and `cluster exec` | `cuenv task login` renders the verified laptop kubeconfig for the external Warpgate listener. `cuenv task admin` provides temporary privileged recovery contexts. No gateway credentials are required for the lab. |
| `node add` | The three reviewed slots form the normal bring-up path. Arbitrary worker pools, incremental expansion and topology changes remain gaps. |
| `node remove` and `cluster delete` | Explicit decommission only. The lifecycle provider refuses all deletes and replacements. The local order provider also refuses to delete a server. No automated drain, fencing, quorum change or cancellation. |
| `upgrade talos` and `upgrade k8s` | Guarded maintenance tasks remain separate. Machine revisions are immutable. Plan a separate healthy rolling upgrade and reconcile state under review. |
| `etcd snapshot` and `etcd restore` | Explicit encrypted backup and isolated recovery tasks remain. Restore requires fencing, the original PKI, snapshot verification and separate approval. No restore on a failed bootstrap probe. |

## Provider contract

Cuenv 0.92.1 supports a local Terraform protocol provider through `providers.cloud.path`. The [provider](provider/main.go) uses SDK v2.39.0. The [graph](lifecycle/graph.cue) supplies public, typed arguments, stable addresses and dependencies. The engine owns plans, state locking, checkpoints and imports. The adapter executes only fixed operations from the reviewed project. It accepts no shell text from state. The provider observes before and after a mutation and retries observations only. It never clears an ID on an ambiguous read. Credentials arrive through scoped infrastructure policies and stay out of arguments, state and diagnostics. Protect the checkout, temporary storage, SSH credentials, Infisical and the state backend as privileged infrastructure.

Use only `infrastructure/rawkode-cloud` for production. Never start a second controller with the legacy `projects/rawkode.cloud` state. Before any apply, the [state and ownership checks](PRODUCTION.md#before-any-provider-writes) must pass. The approved EUR ceilings and one-month term are part of the immutable order intent. The local order adapter uses the Scaleway v1 create endpoint once after claiming an exclusive, fsynced intent. It verifies the protected server and attaches the exact reserved address with the pinned Scaleway CLI. Reviewed IDs and live revalidation bridge the projects. Only public addresses, intent and receipts are recorded on the single durable commissioning authority. This fence depends on that host and its ledger surviving interruption. It does not provide cross-host idempotency. No provider-side idempotency is assumed. The lifecycle provider needs privileged Talos credentials that the registry providers should never receive. It verifies the public CA fingerprint before cluster operations. Actions use the isolated environment. The external access and first-boot ACLs must already be proven. The external gateway service is installed after convergence. Login and credential rotation are verified independently.

A platform revision change or observed drift can trigger repair. The Kubernetes ownership records contain only the CA fingerprint and revision. Missing ownership on an existing installation needs investigation. The provider checks selected live invariants, not every Talos setting, chart-rendered object or secret byte. It uses the reserved cp01 endpoint. Review source changes and the build alongside the plan. A state or program rollback cannot undo a disk write or restore an earlier quorum.

## Interruption and adoption

1. Stop competing operators. Keep the same state identity, directory, public inputs, PKI and backend. Check `cuenv i state list`. If Cuenv saved a local recovery record after a backend write failure, inspect the failure and use `cuenv i state recover` on the same host and backend. Do not force it past a serial conflict.
2. If a paid create loses its reply, the durable `order-cpNN.intent` blocks another POST even if the API still lists zero results. Never delete, expire, clone or reset the ledger. On the same authority reconcile the exact project, zone, unique name, protection, offer, enabled option and tags including the recorded random intent tag. Verify the live server UUID, private network, VLAN and exact attached IPAM reservation. A missing attachment after a lost response requires separately approved repair on that verified UUID. If any evidence is missing or ambiguous, stop and resolve it with Scaleway. From `infrastructure/rawkode-cloud`, import only after independent confirmation.

```sh
attrs=$(cue export . -e infrastructure.resources.cp01.configuration |
  jq -c --arg id "$VERIFIED_SERVER_UUID" '.+{server_id:$id}')
cuenv i import cloud_order.cp01 "$attrs"
cuenv i plan
```

3. The separate `disk-<UUID>.intent` covers the approved serial, path, image digest, schematic, isolation, CA, network and slot. A successful byte-for-byte readback on the verified rescue host produces a `.verified` receipt before reboot. An incomplete write, missing receipt or uncertain reboot must be fenced and independently investigated. Never fabricate a receipt, clear signatures or resume writing. Verify the booted machine via the independent console and current provider inventory. Authenticated adoption also requires the exact running schematic and redacted active and persistent configuration projections including disk, installer, private interfaces, firewall rules, SANs, node IP and etcd subnets. For bootstrap confirm the intended CA, identity and complete voting membership. A timeout, partial quorum or learner is insufficient.
4. Import only the verified missing resource. Cuenv passes an opaque identifier to the local provider. Supply only the exact public configuration. For the combined graph resolve output descriptors to the verified IDs and values in provider state and the authority ledger. Import and the subsequent refresh both check live state. For example, after a successful bootstrap with a lost response, run the following from `infrastructure/rawkode-cloud` for the combined graph.

```sh
attrs=$(cue export . -e infrastructure.resources.quorum.configuration | jq -c .)
cuenv i import cloud_etcd.quorum "$attrs"
cuenv i plan
```

For an install use `install_cp01.configuration` and `cloud_install.install_cp01`. Apply only after verifying the new digest, the remaining changes and the absence of a duplicate create. If the original cluster is degraded, restore separately. No normal apply authorizes disaster recovery.

## Disposable acceptance

Use the [lab quickstart](README.md#run-the-disposable-lab) to install the pinned local tools, sync and build. The [installer](tests/tools.sh) verifies all SHA-256 sums. For the provider contract and all non-VM checks, run these commands from `projects/rawkode.cloud` after setup.

```sh
go -C provider test -mod=readonly ./...
go -C provider vet -mod=readonly ./...
bash tests/lab.sh production
bash tests/lab.sh metal-plan
bash tests/lab.sh order-ok
bash tests/lab.sh order
bash tests/lab.sh fixture
bash tests/lab.sh api
bash tests/lab.sh qemu-plan
```

Each invocation uses an empty temporary module, local provider path, clean Cuenv environment and loopback libSQL database. The script rejects a different backend. Tests use `cuenv i plan --json`, `cuenv i apply --yes --expect-plan` and `cuenv i import`. Automatic approval is restricted to the disposable lab.

- `production` exercises the combined 17 local-provider resources with simulated registry outputs, orders and transports. It drives both approvals and verifies a no-op and tamper refusal. A separate CUE check covers all 25 declarations, including the registry resources.
- `metal-plan` tests the actual lifecycle composition with synthetic admission and local state. `order-ok` tests an acknowledged create and attachment. `order` uses the actual order provider and journal with only HTTP and Scaleway CLI doubles. It loses the POST reply, retries against stale empty inventory, rejects mismatched identity, tag and attachment, and proves one POST through verified import and no-op. The separate hardware checks use simulated SSH and provider responses with real disposable machine configuration and test both incomplete and acknowledged disk writes. The quote and order-render tests use read-only CLI fixtures.
- `fixture` exercises the ten-resource provider against doubles. The production quorum adapter reads simulated Talos responses using a disposable CA. It rejects a wrong CA and a learner. Lost disk and bootstrap replies require import. Assert one write per disk, one bootstrap, no-op reapply, drift repair, stale plan refusal, unavailable read refusal and destructive replacement refusal.
- `api` starts real etcd 3.6.8 and Kubernetes API v1.36.0 with new local TLS credentials. It exercises the Gateway resource, verifies 12 established CRDs, checks a no-op, deletes one disposable CRD, repairs it and checks the next no-op. There are no kubelets in this test.
- `qemu-plan` tests the six-resource lab plan without VMs. On a **dedicated isolated** Linux host with KVM, TUN, QEMU, required networking privileges, compatible firmware, egress for pinned images and an unused private subnet, use the one-command VM entry point in the quickstart. Only authorize this after external isolation is in place. The Talos ISO maintenance preset supplies three unconfigured VMs. Cuenv applies the three machine configurations, bootstraps etcd, applies Gateway API and installs Cilium. The lab omits Scaleway and Infisical. It checks membership, Ready nodes and Cilium on refresh, prints evidence and destroys its own VMs on exit. Treat a blocked or unrun VM test as missing live evidence.

## Before retiring the CLI

Require independent Cloud and CUE review, real three-node results and retry evidence on isolated hardware, current Talos support, verified provider adoption, externally isolated first boot, safe image and rescue provenance, authenticated recovery independent of everyday access, credential rotation, platform drift repair, audit and off-site restore drills. Qualify worker expansion, rolling changes, node removal and decommission separately. Keep the old sources until those decisions are explicit.
