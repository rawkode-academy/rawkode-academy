# Sourced inside the empty lab. Real TLS-authenticated API + etcd, no kubelets.
[[ $(kube-apiserver --version) == "Kubernetes v1.36.0" ]]
[[ $(etcd --version | head -1) == "etcd Version: 3.6.8" ]]
free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }
client=http://127.0.0.1:$(free_port)
peer=http://127.0.0.1:$(free_port)
secure=$(free_port)
openssl req -newkey rsa:2048 -nodes -x509 -days 1 -subj /CN=lab \
  -keyout ca.key -out ca.crt 2>/dev/null
for use in server client; do
  subject=/CN=localhost
  if [[ $use == client ]]; then subject=/CN=lab/O=system:masters; fi
  openssl req -new -nodes -newkey rsa:2048 -subj "$subject" -keyout "$use.key" -out "$use.csr" 2>/dev/null
  openssl x509 -req -CA ca.crt -CAkey ca.key -CAcreateserial -days 1 \
    -in "$use.csr" -out "$use.crt" -extfile <(echo subjectAltName=IP:127.0.0.1) 2>/dev/null
done
openssl genrsa -out sa.key 2048 2>/dev/null
etcd --data-dir="$work/data" --listen-client-urls="$client" --advertise-client-urls="$client" \
  --listen-peer-urls="$peer" --initial-advertise-peer-urls="$peer" --initial-cluster="default=$peer" >etcd.log 2>&1 &
etcd=$!
kube-apiserver --etcd-servers="$client" --disable-admission-plugins=ValidatingAdmissionWebhook --bind-address=127.0.0.1 --advertise-address=127.0.0.1 \
  --secure-port="$secure" --client-ca-file=ca.crt --tls-cert-file=server.crt --tls-private-key-file=server.key \
  --service-cluster-ip-range=10.96.0.0/24 --service-account-key-file=sa.key --service-account-signing-key-file=sa.key \
  --service-account-issuer=https://localhost --authorization-mode=RBAC >api.log 2>&1 &
api=$!
export KUBECONFIG="$work/lab.config"
kubectl config set-cluster lab --server="https://127.0.0.1:$secure" --certificate-authority=ca.crt >/dev/null
kubectl config set-credentials lab --client-certificate=client.crt --client-key=client.key >/dev/null
kubectl config set-context lab --cluster=lab --user=lab >/dev/null
kubectl config use-context lab >/dev/null
for ((i=0;i<100;i++)); do
  if kubectl --request-timeout=2s get --raw=/readyz >/dev/null 2>&1; then break; fi
  kill -0 "$api" || { tail -4 api.log; exit 1; }
  sleep .2
done
kubectl get --raw=/readyz
echo
# Just the production CRD resource and adapter. Replace the Talos credential
# acquisition boundary with the generated loopback kubeconfig.
cp "$src/ops/gateway.sh" ops/
cp -r "$src/third_party" .
(cd "$src" && cue export ./model -e production.versions.gatewayAPI --out text) >version
echo "Checking bundled Gateway API $(cat version) against isolated Kubernetes"
sed -i 's/resources:_graph.resources/resources:gateway:{type:_graph.resources.gateway.type,configuration:_graph.resources.gateway.configuration}/' env.cue
cat >ops/resource.sh <<'ADAPTER'
set -euo pipefail
exec 3>&1 >/dev/null
exec 2>>adapter.err
[[ $1 == gateway ]]
action=$2
export KUBECONFIG="$PWD/lab.config"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
status() { printf '%s\n' "$1" >&3; exit 0; }
fleet=$(jq -n --arg v "$(cat version)" '{versions:{gatewayAPI:$v}}')
source ops/gateway.sh
ADAPTER
api_test() {
  jq -e '.data.summary.create==1' result >/dev/null
  echo "Applying 12 bundled CRDs"
  apply
  kubectl wait crd --all --for=condition=Established --timeout=60s
  [[ $(kubectl get crd -o name | wc -l) == 12 ]]
  plan
  jq -e '.data.summary.unchanged==1' result >/dev/null
  apply
  # Only the ephemeral API server started here can be selected.
  [[ $(kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}') == "https://127.0.0.1:$secure" ]]
  echo "Checking drift detection and repair"
  kubectl delete crd gateways.gateway.networking.k8s.io --timeout=30s
  plan
  jq -e '.data.summary.update==1' result >/dev/null
  apply
  kubectl get crd gateways.gateway.networking.k8s.io -o name
  # There are no webhook pods here. Simulate controller status and events only.
  # Exercise the actual adapter and RBAC against this loopback API.
  (cd "$src" && python3 -I ops/platform.py render)
  mkdir -p projects/rawkode.cloud/{.tmp,ops} infrastructure/rawkode-cloud
  cp -r "$src"/{render,model} projects/rawkode.cloud/
  rm -f projects/rawkode.cloud/model/site.cue
  cp "$src"/ops/platform.py projects/rawkode.cloud/ops/
  cp "$src"/.tmp/external-secrets-*.tgz projects/rawkode.cloud/.tmp/
  (cd projects/rawkode.cloud && python3 -I "$src/tests/platform.py" "$secure")
  plan
  jq -e '.data.summary.unchanged==1' result >/dev/null
}
