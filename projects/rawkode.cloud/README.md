# Rawkode Cloud operations

The production profile targets three schedulable Talos control planes on monthly EM-A610R-NVMe servers in fr-par-1. Each server has its own etcd member. Three healthy voters tolerate a single failed voter. All three share a zone. The bootstrap endpoint uses the first server's private IP. A stable, redundant API endpoint and a tested loss-of-node procedure are still required before relying on automated failover.

The platform bundle installs External Secrets and the Academy observer binding. Cilium, Gateway API CRDs, Flux and the Infisical store are bootstrapped by the CLI. Mayastor is disabled. No storage class, public application route, Tartan, Rivet or CI runner is deployed. The old single-host application layout needs a separate storage and recovery plan.

## Validate locally

From the repository root, run the following commands. The configuration view, tests and kubeconfig generator do not need production secrets. Use talosctl v1.13.14 to match CI. Without TALOSCTL_VALIDATE the tests only use the embedded Talos parser.

```sh
cuenv sync -A
cd projects/rawkode.cloud
TALOSCTL_VALIDATE="$(command -v talosctl)" go test -mod=readonly ./...
go vet -mod=readonly ./...
go build -mod=readonly -o /tmp/rkc .
kubectl kustomize gitops
python3 verify_identity.py
/tmp/rkc cluster status --config clusters/production.yaml
```

## Before ordering any hardware

1. Confirm billing is active and inspect the Scaleway project, server inventory, available offer, monthly commitment, installation fee and Private Network charges. A failed install can leave a billable server. Keep a single operator in charge of provisioning.
2. Deploy the Academy identity change and apply D1 migration 0031. Check discovery at [id.rawkode.academy](https://id.rawkode.academy/.well-known/openid-configuration). Confirm the configured subject against the intended account. A new identity must be independently verified before changing the subject and matching binding.
3. Publish the reviewed platform bundle from main. The Rawkode Cloud workflow validates pull requests and pushes a commit tag before moving latest on main. The cluster must be able to fetch the bundle without credentials. Test with a clean registry config and inspect the resulting manifests. Keep publication rights restricted to the release workflow. If private pulls are required, configure Flux registry authentication first.
4. Provide a trusted operator route to the production VPC and production-private network in Paris before first boot. Confirm DHCP, a non-overlapping RFC1918 range, and upstream isolation for the unauthenticated Talos maintenance API on IPv4 and IPv6. Restrict access to the provisioning host. Check that Ubuntu and Talos use the configured predictable interface name (initially eno1). The Ubuntu pivot checks the uplink before wiping the OS disk and data disk signatures. Use only new empty servers.
5. Configure restricted NetBird peers and DNS for the three production-control-plane-NN.rka.internal names. Permit the observer to TCP 6443 only and recovery operators to TCP 50000. Keep etcd, kubelet and trust traffic between nodes. The host rule admits private and overlay ranges. Apply tighter peer and network ACLs. Confirm external access is blocked independently, including during bootstrap.
6. Use a privileged operator environment with INFISICAL_CLIENT_ID and INFISICAL_CLIENT_SECRET. Verify SCW_ACCESS_KEY, SCW_SECRET_KEY and NETBIRD_SETUP_KEY in the production Infisical project under /projects/rawkode-cloud. Limit key use, lifetime and groups. Audit the kubernetes tag used by the secret store. Never tag provider, Talos or recovery credentials for workload access. Check whether old cluster secrets remain before selecting new or recovery credentials. Store recovery copies securely outside the cluster.

```sh
DOCKER_CONFIG="$(mktemp -d)" flux pull artifact \
  oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform:latest \
  --output="$(mktemp -d)"
```

## Commission one server at a time

Each order command below spends money. The CLI checks inventory, order name and pool size. It waits for the private network attachment and IPAM allocation, derives a boot schematic with the assigned VLAN and starts Ubuntu installation. Only the base schematic, interface and VLAN settings go to Image Factory. The CLI sends machine credentials over the private route. Use the provider console to inspect any failure before retrying. Re-running create against existing inventory is intentionally blocked.

```sh
/tmp/rkc cluster create -e production --confirm-order production-control-plane-01
```

Stop here until boot, VLAN addressing, external isolation, NetBird access and the login tests below work. In the recovery shell check node readiness, control-plane internal addresses, etcd membership, Cilium and Flux. Verify the External Secrets deployment and ClusterSecretStore are Ready. Capture a snapshot. A single node and a two-member etcd cluster both have zero failure tolerance.

```sh
/tmp/rkc node add --cluster production --role control-plane --confirm-order production-control-plane-02
```

Wait for the new member to be healthy and caught up. An accepted config does not prove a successful join. Repeat those checks after adding the final server.

```sh
/tmp/rkc node add --cluster production --role control-plane --confirm-order production-control-plane-03
/tmp/rkc cluster status --config clusters/production.yaml --live
```

Live status uses privileged operator credentials. It expects the full declared inventory and Ready nodes, Cilium and the Flux bootstrap objects. Check etcd quorum and workload health separately. Establish off-cluster monitoring and alerts for API availability, disk space, etcd, reconciliation and backup age before placing customer data here.

## Academy login

Install kubectl and [kubelogin](https://github.com/int128/kubelogin) as the oidc-login plugin. A local keyring and a browser on the same device are required. From an authorised operator shell export **only** the public Kubernetes CA. Verify the CA fingerprint out of band before trusting another copy.

```sh
/tmp/rkc cluster exec --cluster production
# Inside the temporary operator shell
mkdir -p "$HOME/.kube"
kubectl config view --raw --minify -o jsonpath='{.clusters[0].cluster.certificate-authority-data}' | base64 -d > "$HOME/.kube/rawkode-ca.crt"
exit
```

From a normal NetBird session, run the checks below. Use slot 2 or 3 for an alternate endpoint after those servers have joined.

```sh
/tmp/rkc cluster kubeconfig --ca-file "$HOME/.kube/rawkode-ca.crt" --slot 1 > "$HOME/.kube/rawkode-cloud"
export KUBECONFIG="$HOME/.kube/rawkode-cloud"
kubectl auth whoami
kubectl auth can-i get nodes
kubectl auth can-i get secrets
kubectl auth can-i create pods/exec
kubectl auth can-i create clusterrolebindings
```

Expect the academy-prefixed subject, then yes, no, no, no. Test a second Academy account and confirm the API rejects it. The API checks RS256, the issuer, the dedicated rawkode-cloud-kubectl audience and the exact subject. No group claims grant privileges. Revoke the binding and NetBird device immediately if access is lost, then revoke Academy sessions and clear the local token cache. A signed token can remain valid until expiry. The older rawkode-cloud Teleport client is unused. This path has no session recording or approval workflow.

## Recovery and upgrades

Use `/tmp/rkc cluster exec --cluster production` for elevated work. It fetches Talos credentials from Infisical and creates temporary admin files. Exiting deletes the files but cannot revoke copied credentials. Keep encrypted offline copies of the cluster secrets and Talos credentials with a tested private access path independent of Academy, Infisical and NetBird. Check `talosctl etcd members`, `talosctl etcd status`, `kubectl get nodes -o wide`, `kubectl get clustersecretstores` and `flux get all -A` using the intended node.

```sh
umask 077
/tmp/rkc etcd snapshot --cluster production --output "production-$(date -u +%Y%m%dT%H%M%SZ).db"
```

The snapshot contains secrets in plaintext. Encrypt it immediately on a protected volume, store it off-site with retention, automate the schedule and verify restore in an isolated environment. Back up application data separately. The restore command streams recovery data to Talos and requires --confirm-restore. Follow the [Talos recovery procedure](https://docs.siderolabs.com/talos/v1.13/build-and-extend-talos/cluster-operations-and-maintenance/disaster-recovery) for the bootstrap and quorum steps. Never restore over a healthy cluster.

Review version changes and capture a snapshot before upgrades. Both upgrade commands require --node on private clusters. Verify all three members, Ready nodes and reconciliation again before touching another node. The API flags use the Talos 1.13 machine contract. Revalidate the renderer before a minor version upgrade. Private control-plane removal is blocked because the legacy removal path has no drain or etcd coordination. Cluster deletion still destroys the fleet after explicit confirmation.

For a faulty platform release, revert the source change and promote the previous validated commit from main. If necessary suspend the bootstrap Kustomization with an operator credential, pin its OCIRepository to the last known good digest, then resume reconciliation and verify health. Keep the Academy observer binding disabled until the intended subject is confirmed.
