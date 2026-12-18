package cmd

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/x509"
	"encoding/pem"
	"math/big"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"github.com/siderolabs/talos/pkg/machinery/config/configloader"
	"github.com/spf13/cobra"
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
	return cfg
}

func TestProductionRender(t *testing.T) {
	cfg := production(t)
	t.Setenv("TALOS_NODE_FQDN_SUFFIX", "rka.internal")
	if !cfg.Cluster.PrivateManagement || cfg.Cluster.AcademySubject == "" || cfg.Cluster.EffectiveFluxVersion() == "latest" || cfg.NodePools[0].DesiredSize() != 3 || cfg.NodePools[0].BillingCycle != "monthly" {
		t.Fatal("invalid production settings")
	}
	secrets, err := talos.GenerateSecretsYAML(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	assets, err := talos.GenerateConfig(context.Background(), talos.GenConfigParams{ClusterName: "production", Endpoint: "10.1.1.2", TalosVersion: cfg.Cluster.TalosVersion, KubernetesVersion: cfg.Cluster.KubernetesVersion, TalosSchematic: cfg.Cluster.TalosSchematic, InstallDisk: cfg.NodePools[0].Disks.OS, SecretsYAML: secrets})
	if err != nil {
		t.Fatal(err)
	}
	for role, base := range map[string][]byte{config.NodeTypeControlPlane: assets.ControlPlane, config.NodeTypeWorker: assets.Worker} {
		name := "production-" + role + "-01"
		rendered, err := renderNodeTalosConfig(cfg, base, name, role, "10.1.1.2", 122)
		if err != nil {
			t.Fatal(err)
		}
		if _, err = appendManagement(rendered, cfg, ""); err == nil {
			t.Fatal("missing NetBird key allowed")
		}
		rendered, err = appendManagement(rendered, cfg, "test-only")
		if err != nil {
			t.Fatal(err)
		}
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
		for _, expected := range []string{"kind: HostnameConfig", "hostname: " + name, "kind: NetworkRuleConfig", "kind: ExtensionServiceConfig", "50000", "6443", "kind: VLANConfig", "kind: DHCPv4Config", "vlanID: 122", "name: eno1.122", "factory.talos.dev/metal-installer/" + cfg.Cluster.TalosSchematic + ":" + cfg.Cluster.TalosVersion, "validSubnets:", "10.1.1.2/32"} {
			if !bytes.Contains(rendered, []byte(expected)) {
				t.Errorf("%s is missing %s", role, expected)
			}
		}
		for _, expected := range []string{"oidc-issuer-url: " + talos.AcademyIssuer, "oidc-client-id: " + talos.AcademyClient, "oidc-required-claim: sub=" + cfg.Cluster.AcademySubject, "oidc-username-claim: sub", "oidc-username-prefix:", "advertisedSubnets:"} {
			if bytes.Contains(rendered, []byte(expected)) != (role == config.NodeTypeControlPlane) {
				t.Errorf("%s: incorrect %s", role, expected)
			}
		}
		if bytes.Contains(rendered, []byte("oidc-groups-claim")) {
			t.Fatal("untrusted groups enabled")
		}
	}
}

func TestProductionKubeconfig(t *testing.T) {
	cfg := production(t)
	t.Setenv("TALOS_NODE_FQDN_SUFFIX", "rka.internal")
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	template := &x509.Certificate{IsCA: true, BasicConstraintsValid: true, SerialNumber: big.NewInt(2), KeyUsage: x509.KeyUsageCertSign}
	cert, err := x509.CreateCertificate(rand.Reader, template, template, pub, priv)
	if err != nil {
		t.Fatal(err)
	}
	ca := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert})
	data, err := academyKubeconfig(cfg, ca, 2)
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
	if out.Clusters[ctx.Cluster].Server != "https://production-control-plane-02.rka.internal:6443" {
		t.Fatal("unexpected endpoint")
	}
	user := out.AuthInfos[ctx.AuthInfo]
	if user.Exec == nil || user.Exec.Command != "kubectl" || user.Token != "" || len(user.ClientKeyData) > 0 || len(user.ClientCertificateData) > 0 {
		t.Fatal("expected exec auth only")
	}
	args := strings.Join(user.Exec.Args, " ")
	for _, arg := range []string{"--oidc-pkce-method=S256", "--oidc-redirect-url=http://127.0.0.1:18000/", "--oidc-client-id=" + talos.AcademyClient, "--token-cache-storage=keyring"} {
		if !strings.Contains(args, arg) {
			t.Error("missing " + arg)
		}
	}
	if _, err = academyKubeconfig(cfg, ca, 4); err == nil {
		t.Fatal("bad slot accepted")
	}
	if _, err = academyKubeconfig(cfg, append(ca, []byte("private data")...), 1); err == nil {
		t.Fatal("extra data accepted")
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
	if err := order(); err != nil {
		t.Fatal(err)
	}
	var nodes []core.Node
	for n := 1; n <= 3; n++ {
		host := pooledNodeName("production", "control-plane", n)
		state.Nodes = append(state.Nodes, cluster.NodeState{Name: host, Role: config.NodeTypeControlPlane, Pool: "control-plane", Status: cluster.NodeStatusReady})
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
