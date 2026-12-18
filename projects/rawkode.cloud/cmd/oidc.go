package cmd

import (
	"bytes"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"os"

	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"github.com/spf13/cobra"
	"k8s.io/client-go/tools/clientcmd"
	api "k8s.io/client-go/tools/clientcmd/api"
)

func init() {
	cmd := &cobra.Command{Use: "kubeconfig", Short: "Print an Academy OIDC kubeconfig from the public Kubernetes CA (offline)", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, args []string) error {
		path, _ := cmd.Flags().GetString("config")
		file, _ := cmd.Flags().GetString("ca-file")
		slot, _ := cmd.Flags().GetInt("slot")
		cfg, err := config.Load(path)
		if err != nil {
			return err
		}
		ca, err := os.ReadFile(file)
		if err != nil {
			return err
		}
		data, err := academyKubeconfig(cfg, ca, slot)
		if err != nil {
			return err
		}
		_, err = cmd.OutOrStdout().Write(data)
		return err
	}}
	cmd.Flags().String("config", "clusters/production.yaml", "Cluster config")
	cmd.Flags().String("ca-file", "", "Trusted PEM Kubernetes cluster CA certificate")
	cmd.Flags().Int("slot", 1, "Control-plane node number on NetBird")
	clusterCmd.AddCommand(cmd)
}

// Construct from scratch. Never read the admin kubeconfig, Infisical or
// Scaleway for an everyday login. Emit no bearer token or client key.
func academyKubeconfig(cfg *config.Config, ca []byte, slot int) ([]byte, error) {
	if !cfg.Cluster.PrivateManagement || cfg.Cluster.AcademySubject == "" {
		return nil, fmt.Errorf("private Academy access is disabled")
	}
	pool, err := cfg.FirstNodePoolByType(config.NodeTypeControlPlane)
	if err != nil {
		return nil, err
	}
	if slot < 1 || slot > pool.DesiredSize() {
		return nil, fmt.Errorf("unknown control-plane slot %d", slot)
	}
	block, rest := pem.Decode(ca)
	if block == nil || block.Type != "CERTIFICATE" || len(bytes.TrimSpace(rest)) != 0 {
		return nil, fmt.Errorf("expected one PEM CA certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil || !cert.IsCA {
		return nil, fmt.Errorf("expected a CA certificate")
	}
	host := managementDNS(pooledNodeName(cfg.Environment, pool.Name, slot))
	name := "rawkode-cloud-" + cfg.Environment
	out := api.NewConfig()
	// Re-encode only the public certificate even if the input had leading data.
	out.Clusters[name] = &api.Cluster{Server: "https://" + host + ":6443", CertificateAuthorityData: pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert.Raw})}
	out.AuthInfos["academy"] = &api.AuthInfo{Exec: &api.ExecConfig{
		APIVersion: "client.authentication.k8s.io/v1", Command: "kubectl", InteractiveMode: api.IfAvailableExecInteractiveMode,
		Args: []string{"oidc-login", "get-token", "--oidc-issuer-url=" + talos.AcademyIssuer, "--oidc-client-id=" + talos.AcademyClient, "--listen-address=127.0.0.1:18000", "--oidc-redirect-url=http://127.0.0.1:18000/", "--oidc-pkce-method=S256", "--token-cache-storage=keyring"},
	}}
	out.Contexts[name] = &api.Context{Cluster: name, AuthInfo: "academy"}
	out.CurrentContext = name
	return clientcmd.Write(*out)
}
