package cmd

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"github.com/siderolabs/talos/pkg/machinery/config/configloader"
	"github.com/spf13/cobra"
	"gopkg.in/yaml.v3"
	core "k8s.io/api/core/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
	"k8s.io/client-go/tools/clientcmd"
)

func production(t *testing.T) *config.Config {
	t.Helper()
	cfg, err := config.Load("../clusters/production.yaml")
	if err != nil {
		t.Fatal(err)
	}
	cfg.Flux.OCIDigest = "sha256:" + strings.Repeat("b", 64)
	cfg.Cluster.GatewayIP = "10.77.0.21"
	cfg.Cluster.RecoveryIP = "10.77.0.22"
	return cfg
}

func TestProductionRender(t *testing.T) {
	cfg := production(t)
	t.Setenv("TALOS_NODE_FQDN_SUFFIX", "rka.internal")
	if !cfg.Cluster.PrivateManagement || cfg.Cluster.EffectiveFluxVersion() == "latest" || cfg.NodePools[0].DesiredSize() != 3 || cfg.NodePools[0].BillingCycle != "monthly" {
		t.Fatal("invalid production settings")
	}
	cfg.Cluster.TalosSchematic = strings.Repeat("a", 64)
	secrets, err := talos.GenerateSecretsYAML(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	assets, err := talos.GenerateConfig(context.Background(), talos.GenConfigParams{ClusterName: "production", Endpoint: "10.77.0.11", TalosVersion: cfg.Cluster.TalosVersion, KubernetesVersion: cfg.Cluster.KubernetesVersion, TalosSchematic: cfg.Cluster.TalosSchematic, InstallDisk: cfg.NodePools[0].Disks.OS, SecretsYAML: secrets})
	if err != nil {
		t.Fatal(err)
	}
	cfg.NodePools = append(cfg.NodePools, config.NodePoolConfig{Name: "worker", Type: "worker", Size: 1, ReservedPrivateIPs: []string{"10.77.0.14"}})
	for i := range 4 {
		role, base := config.NodeTypeControlPlane, assets.ControlPlane
		slot := i + 1
		if i == 3 {
			role, base, slot = config.NodeTypeWorker, assets.Worker, 1
		}
		name := pooledNodeName("production", role, slot)
		ip := fmt.Sprintf("10.77.0.%d", 11+i)
		profile := *cfg
		if i < 3 {
			profile.NodePools = cfg.NodePools[:1]
		}
		rendered, err := renderNodeTalosConfig(&profile, base, name, role, ip, 122)
		if err != nil {
			t.Fatal(err)
		}
		assertIngress(t, rendered, i == 3)
		if validator := os.Getenv("TALOSCTL_VALIDATE"); validator != "" {
			path := filepath.Join(t.TempDir(), role+".yaml")
			if err := os.WriteFile(path, rendered, 0600); err != nil {
				t.Fatal(err)
			}
			if out, err := exec.Command(validator, "validate", "--mode", "metal", "--config", path).CombinedOutput(); err != nil {
				t.Fatalf("%s validation: %v: %s", role, err, out)
			}
		}
		if _, err = configloader.NewFromBytes(rendered); err != nil {
			t.Fatalf("%s Talos config: %v", role, err)
		}
		for _, expected := range []string{"kind: HostnameConfig", "hostname: " + name, "kind: NetworkRuleConfig", "50000", "6443", "kind: VLANConfig", "kind: DHCPv4Config", "vlanID: 122", "name: eno1.122", "factory.talos.dev/metal-installer/" + cfg.Cluster.TalosSchematic + ":" + cfg.Cluster.TalosVersion, "validSubnets:", ip + "/32"} {
			if !bytes.Contains(rendered, []byte(expected)) {
				t.Errorf("%s is missing %s", role, expected)
			}
		}
		if bytes.Contains(rendered, []byte("advertisedSubnets:")) != (role == config.NodeTypeControlPlane) {
			t.Fatal("incorrect etcd addresses")
		}
		for _, denied := range []string{"oidc-", "authentication-config", "netbird", "100.64.0.0/10", "ExtensionServiceConfig"} {
			if bytes.Contains(rendered, []byte(denied)) {
				t.Errorf("unexpected %s", denied)
			}
		}
	}
}

func assertIngress(t *testing.T, rendered []byte, worker bool) {
	t.Helper()
	members := []string{"10.77.0.11/32", "10.77.0.12/32", "10.77.0.13/32"}
	controlPlanes := members
	if worker {
		members = append(members, "10.77.0.14/32")
	}
	want := map[string][]string{
		"tcp[6443]":        append(members, "10.77.0.21/32", "10.77.0.22/32"),
		"tcp[50000]":       {"10.77.0.22/32"},
		"tcp[50001 10250]": members,
		"tcp[2379 2380]":   controlPlanes,
		"tcp[4240 4244]":   members,
		"udp[8472]":        members,
	}
	defaultBlock := false
	decoder := yaml.NewDecoder(bytes.NewReader(rendered))
	for {
		var rule struct {
			Kind         string
			PortSelector struct {
				Ports    []int
				Protocol string
			} `yaml:"portSelector"`
			Ingress yaml.Node
		}
		if err := decoder.Decode(&rule); err == io.EOF {
			break
		} else if err != nil {
			t.Fatal(err)
		}
		if rule.Kind == "NetworkDefaultActionConfig" {
			if defaultBlock || rule.Ingress.Value != "block" {
				t.Fatal("unexpected default action")
			}
			defaultBlock = true
		}
		if rule.Kind != "NetworkRuleConfig" {
			continue
		}
		ports := rule.PortSelector.Protocol + fmt.Sprint(rule.PortSelector.Ports)
		var sources []struct{ Subnet string }
		if err := rule.Ingress.Decode(&sources); err != nil {
			t.Fatal(err)
		}
		var got []string
		for _, src := range sources {
			got = append(got, src.Subnet)
		}
		if len(got) == 0 || !reflect.DeepEqual(got, want[ports]) {
			t.Fatalf("unexpected access to %s from %v", ports, got)
		}
		delete(want, ports)
	}
	if !defaultBlock || len(want) != 0 {
		t.Fatal("missing firewall rules", want)
	}
}

func TestProductionKubeconfig(t *testing.T) {
	data, err := academyKubeconfig()
	if err != nil {
		t.Fatal(err)
	}
	out, err := clientcmd.Load(data)
	if err != nil {
		t.Fatal(err)
	}
	if err = clientcmd.Validate(*out); err != nil {
		t.Fatal(err)
	}
	ctx := out.Contexts[out.CurrentContext]
	if c := out.Clusters[ctx.Cluster]; c.Server != "https://access.rawkode.cloud:8443/rawkode-cloud-production" || c.InsecureSkipTLSVerify || c.CertificateAuthority != "" || len(c.CertificateAuthorityData) > 0 {
		t.Fatal("unexpected endpoint")
	}
	user := out.AuthInfos[ctx.AuthInfo]
	if user.Exec == nil || user.Exec.Command != "kubectl" || user.Token != "" || len(user.ClientKeyData) > 0 || len(user.ClientCertificateData) > 0 {
		t.Fatal("expected exec auth only")
	}
	args := strings.Join(user.Exec.Args, " ")
	for _, arg := range []string{"--oidc-pkce-method=S256", "--oidc-redirect-url=http://127.0.0.1:18000/", "--oidc-client-id=rawkode-cloud-kubectl", "--listen-address=127.0.0.1:18000", "--oidc-issuer-url=https://id.rawkode.academy", "--token-cache-storage=keyring"} {
		if !strings.Contains(args, arg) {
			t.Error("missing " + arg)
		}
	}
	if len(user.Exec.Args) != 8 || strings.Contains(args, "secret") {
		t.Fatal("unexpected exec flags")
	}
}

func TestUnapprovedSources(t *testing.T) {
	cfg, err := config.Load("../clusters/production.yaml")
	if err != nil {
		t.Fatal(err)
	}
	if validateSources(cfg) == nil {
		t.Fatal("checked-in profile must require source approval")
	}
	for _, value := range []string{"", "10.77.0.22", "10.77.0.11", "10.77.0.0", "10.77.0.255", "10.0.0.0/8", "10.96.0.1", "10.111.255.1", "10.244.0.3", "100.64.0.2", "::1", "1.1.1.1", "::ffff:10.77.0.21"} {
		cfg = production(t)
		cfg.Cluster.GatewayIP = value
		if _, err := appendManagement([]byte("machine: {}"), cfg); err == nil {
			t.Fatal("approved invalid gateway", value)
		}
		cfg = production(t)
		cfg.Cluster.RecoveryIP = value
		if value != "10.77.0.22" && validateSources(cfg) == nil {
			t.Fatal("approved invalid recovery", value)
		}
	}
	cfg = production(t)
	if _, err := renderNodeTalosConfig(cfg, nil, "production-control-plane-01", config.NodeTypeControlPlane, "10.77.0.12", 123); err == nil || !strings.Contains(err.Error(), "approved slot") {
		t.Fatal("accepted swapped member")
	}
	cfg.NodePools[0].ReservedPrivateIPs = nil
	if validateSources(cfg) == nil {
		t.Fatal("missing members")
	}
}

func TestProductionGuards(t *testing.T) {
	cfg := production(t)
	if _, err := managementEndpoint(cfg, "203.0.113.1", ""); err == nil {
		t.Fatal("fell back to public")
	}
	cmd := &cobra.Command{}
	cmd.Flags().String("confirm-order", "", "")
	state := &cluster.NodesState{}
	name := "production-control-plane-01"
	order := func() error { return validateOrder(cmd, cfg, &cfg.NodePools[0], state, name, true) }
	if order() == nil {
		t.Fatal("unauthorised server order")
	}
	if err := cmd.Flags().Set("confirm-order", name); err != nil {
		t.Fatal(err)
	}
	if order() == nil {
		t.Fatal("order allowed without price and SSH key approval")
	}
	var top uint32 = 10000
	var zero uint32
	a := &cfg.NodePools[0].OrderApproval
	a.SSHKeyID = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
	a.OfferID = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"
	a.PrivateNetworkOptionID = "cccccccc-cccc-cccc-cccc-cccccccccccc"
	a.Commitment, a.OptionMode = "one_month", "included"
	a.MaxMonthlyCents, a.MaxSetupCents = &top, &zero
	home := t.TempDir()
	t.Setenv("HOME", home)
	if order() == nil {
		t.Fatal("order allowed without a durable journal")
	}
	dir := filepath.Join(home, ".local", "state", "rawkode-cloud")
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "authority"), []byte(cfg.Scaleway.ProjectID), 0600); err != nil {
		t.Fatal(err)
	}
	if err := order(); err != nil {
		t.Fatal(err)
	}
	pending := filepath.Join(dir, "pending.json")
	if err := os.WriteFile(pending, []byte("{"), 0600); err != nil {
		t.Fatal(err)
	}
	if order() == nil {
		t.Fatal("order allowed after interruption")
	}
	if err := os.Remove(pending); err != nil {
		t.Fatal(err)
	}
	digest := cfg.Flux.OCIDigest
	cfg.Flux.OCIDigest = ""
	if order() == nil {
		t.Fatal("order allowed without approved platform")
	}
	cfg.Flux.OCIDigest = digest
	var nodes []core.Node
	for n := 1; n <= 3; n++ {
		host := pooledNodeName("production", "control-plane", n)
		state.Nodes = append(state.Nodes, cluster.NodeState{Name: host, PrivateIP: cfg.NodePools[0].ReservedPrivateIPs[n-1], Role: config.NodeTypeControlPlane, Pool: "control-plane", Status: cluster.NodeStatusReady})
		nodes = append(nodes, core.Node{ObjectMeta: metav1.ObjectMeta{Name: host}, Status: core.NodeStatus{Conditions: []core.NodeCondition{{Type: core.NodeReady, Status: core.ConditionTrue}}}})
	}
	if order() == nil {
		t.Fatal("duplicate cluster order")
	}
	if err := checkMembers(cfg, state, nodes); err != nil {
		t.Fatal(err)
	}
	nodes[2].Status.Conditions[0].Status = core.ConditionFalse
	if checkMembers(cfg, state, nodes) == nil {
		t.Fatal("accepted unavailable member")
	}
	if confirmTarget(newClusterDeleteTestCmd("staging", ""), "confirm-delete", "production") == nil {
		t.Fatal("production delete with wrong confirmation")
	}
}

func TestUpgradeOneNode(t *testing.T) {
	cfg := production(t)
	cmd := &cobra.Command{}
	name := cmd.Flags().String("node", "", "")
	state := &cluster.NodesState{Nodes: []cluster.NodeState{{Name: "first", Status: cluster.NodeStatusReady, PrivateIP: "10.1.1.2"}, {Name: "second", Status: cluster.NodeStatusReady, PrivateIP: "10.1.1.3"}}}
	if _, err := upgradeTargets(cmd, cfg, state); err == nil {
		t.Fatal("bulk upgrade allowed")
	}
	*name = "second"
	nodes, err := upgradeTargets(cmd, cfg, state)
	if err != nil || len(nodes) != 1 || nodes[0].Name != *name {
		t.Fatal(nodes, err)
	}
	*name = "typo"
	if _, err := upgradeTargets(cmd, cfg, state); err == nil {
		t.Fatal("unknown node allowed")
	}
}
