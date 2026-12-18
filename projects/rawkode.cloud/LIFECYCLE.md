# Replacing rkc with Cuenv infrastructure

This standalone change incorporates the infrastructure from #2103 and external access from #2110 without requiring either PR to merge. The infrastructure project declares the VPC, private network, three IP reservations, explicitly requested protected servers and three Infisical objects. The lifecycle project manages Talos and platform convergence. The CLI sources remain intact until a replacement passes acceptance. Do not run both controllers. The provider is a separate Go module and never invokes or imports the legacy CLI.

## Ownership and coverage

| Legacy entry point | Cuenv owner and current limits |
| --- | --- |
| `cluster scaffold` and deprecated `scaffold` | [Inventory](model/production.cue), reviewed orders and [commission](commission.cue) replace YAML generation. The initial scope is one fixed three-control-plane cluster. |
| `cluster create` initialization, network, order and wait | `infrastructure-rawkode-cloud` retains its own state and order addresses. Review the exact offer, billing, network, IPAM and each authorization separately. Wait for protected server identity, attached VLAN and independently verified rescue access before admitting hardware. |
| `cluster create` generation, image, install, Talos configuration and API restriction | `rawkode-cloud` manages `cloud_install.install_cpNN` and `cloud_machine.machine_cpNN`. The operator supplies PKI, isolation, hardware and approvals. Each install checks the exact live order, attachment, image and blank disk before writing and rebooting. Each machine applies its CUE-generated configuration only in maintenance, then checks the authenticated hostname and version. The machine revision includes both approved private sources. First-boot isolation is an external prerequisite. |
| `cluster create` bootstrap and verification | `cloud_etcd.quorum` depends on the three machines. Authenticated probes require all three services preparing and all three data directories empty to initialize. A positive read requires exactly the three private voting peers with no learner. Only cp01 can initiate bootstrap. |
| Post-bootstrap and `cluster bootstrap-secrets` | `cloud_gateway.gateway` verifies the pinned manifest SHA and uses server-side diff and apply. `cloud_cilium.cilium` checks the pinned Helm release and values, daemon set and exact Ready names and addresses. `cloud_platform.platform` installs Flux, pins the OCI source by digest, supplies the workload credential via protected temporary files and checks Flux, ESO and store readiness. Issue the client credential outside IaC and increment `credentialGeneration` on rotation. |
| `cluster status` and operation resume | `cuenv i plan` refreshes the managed resources. `cuenv task health` provides a separate operational check. Unknown identity or connectivity must be investigated. No automatic conversion of the old operation journal. |
| `cluster access` and `cluster exec` | `cuenv task login` renders the verified laptop kubeconfig for the external Warpgate listener. `cuenv task admin` provides temporary privileged recovery contexts. No gateway credentials are required for the lab. |
| `node add` | The three reviewed slots form the normal bring-up path. Arbitrary worker pools, incremental expansion and topology changes remain gaps. |
| `node remove` and `cluster delete` | Explicit decommission only. The lifecycle provider refuses all deletes and replacements. A removed hardware order can still plan a real server deletion in the infrastructure project. No automated drain, fencing, quorum change or cancellation. |
| `upgrade talos` and `upgrade k8s` | Guarded maintenance tasks remain separate. Machine revisions are immutable. Plan a separate healthy rolling upgrade and reconcile state under review. |
| `etcd snapshot` and `etcd restore` | Explicit encrypted backup and isolated recovery tasks remain. Restore requires fencing, the original PKI, snapshot verification and separate approval. No restore on a failed bootstrap probe. |

## Provider contract

Cuenv 0.92.1 supports a local Terraform protocol provider through `providers.cloud.path`. The [provider](provider/main.go) uses SDK v2.39.0. The [graph](lifecycle/graph.cue) supplies public, typed arguments, stable addresses and dependencies. The engine owns plans, state locking, checkpoints and imports. The adapter executes only fixed operations from the reviewed project. It accepts no shell text from state. The provider observes before and after a mutation and retries observations only. It never clears an ID on an ambiguous read. Credentials arrive through scoped infrastructure policies and stay out of arguments, state and diagnostics. Protect the checkout, temporary storage, SSH credentials, Infisical and the state backend as privileged infrastructure.

There are two intentional state boundaries. Stock Cuenv cannot resolve nested references inside the Scaleway provider's option and network sets. Reviewed order IDs and live revalidation bridge them. The lifecycle provider needs privileged Talos credentials that the registry providers should never receive. It verifies the public CA fingerprint before cluster operations. Actions use the isolated environment. The external access and first-boot ACLs must already be proven. The external gateway is commissioned independently after convergence.

A platform revision change or observed drift can trigger repair. The Kubernetes ownership records contain only the CA fingerprint and revision. Missing ownership on an existing installation needs investigation. The provider checks selected live invariants, not every Talos setting, chart-rendered object or secret byte. It uses the reserved cp01 endpoint. Review source changes and the build alongside the plan. A state or program rollback cannot undo a disk write or restore an earlier quorum.

## Interruption and adoption

1. Stop competing operators. Keep the same state identity, directory, public inputs, PKI and backend. Check `cuenv i state list`. If Cuenv saved a local recovery record after a backend write failure, inspect the failure and use `cuenv i state recover` on the same host and backend. Do not force it past a serial conflict.
2. A provider can complete an order and lose the reply **before** Cuenv has an ID to record. A fresh plan may still say create. In the infrastructure project resolve the protected server by exact project, zone, name, offer, network, reservation and tags. Verify it is unique. Import the verified zoned ID with `cuenv i import scaleway_baremetal_server.cp01 'fr-par-1/<UUID>'`. Replan and stop on unexpected changes. Never issue another order while the result is uncertain. Fully automatic resumption here requires a provider-side idempotency key or a durable unique order lookup before Create. The test double does not establish Scaleway API guarantees.
3. For a lost installation response verify serial, image, reboot status, VLAN, private IP and hardware out of band. If writing stopped midway or the machine is still in rescue, fence it and use an approved recovery path. Never clear signatures to make a retry pass. For bootstrap confirm the intended CA, identity and complete voting membership. A timeout, partial quorum or learner is insufficient.
4. Import only the verified missing resource. Cuenv passes an opaque identifier to the local provider. Supply only the exact public configuration. Import and the subsequent refresh both check live state. For example, after a successful bootstrap with a lost response, run the following from `projects/rawkode.cloud`.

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
bash tests/lab.sh metal-plan
bash tests/lab.sh order
bash tests/lab.sh fixture
bash tests/lab.sh api
bash tests/lab.sh qemu-plan
```

Each invocation uses an empty temporary module, local provider path, clean Cuenv environment and loopback libSQL database. The script rejects a different backend. Tests use `cuenv i plan --json`, `cuenv i apply --yes --expect-plan` and `cuenv i import`. Automatic approval is restricted to the disposable lab.

- `metal-plan` tests the actual lifecycle composition with synthetic admission and local state. `order` injects a lost allocation reply in a test provider with a subset of Scaleway arguments. It proves one local allocation after explicit import. The quote and order-render tests use read-only CLI fixtures.
- `fixture` exercises the ten-resource provider against doubles. The production quorum adapter reads simulated Talos responses using a disposable CA. It rejects a wrong CA and a learner. Lost disk and bootstrap replies require import. Assert one write per disk, one bootstrap, no-op reapply, drift repair, stale plan refusal, unavailable read refusal and destructive replacement refusal.
- `api` starts real etcd 3.6.8 and Kubernetes API v1.36.0 with new local TLS credentials. It exercises the Gateway resource, verifies 12 established CRDs, checks a no-op, deletes one disposable CRD, repairs it and checks the next no-op. There are no kubelets in this test.
- `qemu-plan` tests the six-resource lab plan without VMs. On a **dedicated isolated** Linux host with KVM, TUN, QEMU, required networking privileges, compatible firmware, egress for pinned images and an unused private subnet, run `ISOLATED_QEMU_LAB=10.5.0.0/24 bash tests/lab.sh qemu`. Only authorize this after external isolation is in place. The Talos ISO maintenance preset supplies three unconfigured VMs. Cuenv applies the three machine configurations, bootstraps etcd, applies Gateway API and installs Cilium. The lab omits Scaleway, Flux and Infisical. It checks membership, Ready nodes and Cilium on refresh, prints evidence and destroys its own VMs on exit. Treat a blocked or unrun VM test as missing live evidence.

## Before retiring the CLI

Require independent Cloud and CUE review, real three-node results and retry evidence on isolated hardware, current Talos support, verified provider adoption, externally isolated first boot, safe image and rescue provenance, authenticated recovery independent of everyday access, credential rotation, Flux reconciliation, audit and off-site restore drills. Qualify worker expansion, rolling changes, node removal and decommission separately. Keep the old sources until those decisions are explicit.
