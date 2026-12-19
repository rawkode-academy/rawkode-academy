package cmd

import (
	"fmt"

	"github.com/spf13/cobra"
	"k8s.io/client-go/tools/clientcmd"
	api "k8s.io/client-go/tools/clientcmd/api"
)

const (
	gatewayTarget = "rawkode-cloud-production"
	gatewayURL    = "https://access.rawkode.cloud:8443/" + gatewayTarget
)

func init() {
	var output string
	cmd := &cobra.Command{Use: "kubeconfig", Short: "Generate a public Academy login profile for Warpgate (offline)", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, args []string) error {
		data, err := academyKubeconfig()
		if err != nil {
			return err
		}
		if output != "" {
			path, err := expandLocalPath(output)
			if err != nil {
				return err
			}
			if err := writeConfigFile(path, data, false); err != nil {
				return fmt.Errorf("write new profile %s: %w", path, err)
			}
			return nil
		}
		_, err = cmd.OutOrStdout().Write(data)
		return err
	}}
	cmd.Flags().StringVarP(&output, "output", "o", "", "Create a new 0600 profile instead of printing to stdout")
	clusterCmd.AddCommand(cmd)
}

// No inventory, provider credentials or cluster CA on the laptop. Use OS trust
// for the public gateway certificate and Warpgate's native Kubernetes listener.
func academyKubeconfig() ([]byte, error) {
	out := api.NewConfig()
	out.Clusters[gatewayTarget] = &api.Cluster{Server: gatewayURL}
	out.AuthInfos["academy"] = &api.AuthInfo{Exec: &api.ExecConfig{
		APIVersion: "client.authentication.k8s.io/v1", Command: "kubectl", InteractiveMode: api.IfAvailableExecInteractiveMode,
		Args: []string{
			"oidc-login", "get-token", "--oidc-issuer-url=https://id.rawkode.academy",
			"--oidc-client-id=rawkode-cloud-kubectl", "--listen-address=127.0.0.1:18000",
			"--oidc-redirect-url=http://127.0.0.1:18000/", "--oidc-pkce-method=S256", "--token-cache-storage=keyring",
		},
	}}
	out.Contexts[gatewayTarget] = &api.Context{Cluster: gatewayTarget, AuthInfo: "academy"}
	out.CurrentContext = gatewayTarget
	return clientcmd.Write(*out)
}
