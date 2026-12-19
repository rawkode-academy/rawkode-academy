package cmd

import (
	"bytes"
	"crypto/sha256"
	"crypto/x509"
	"embed"
	"encoding/pem"
	"fmt"
	"os"
	"path/filepath"

	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/spf13/cobra"
)

//go:embed warpgate/*
var gatewayFiles embed.FS

func init() {
	var path, caPath, dir string
	cmd := &cobra.Command{Use: "warpgate", Short: "Stage the external Warpgate service and public CA for operator review (offline)", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, args []string) error {
		cfg, err := config.Load(path)
		if err != nil {
			return err
		}
		if err := validateSources(cfg); err != nil {
			return err
		}
		if cfg.Environment != "production" {
			return fmt.Errorf("gateway bundle is only for production")
		}
		ca, err := os.ReadFile(caPath)
		if err != nil {
			return err
		}
		if err := stageGateway(dir, ca, cfg.Cluster.GatewayIP); err != nil {
			return err
		}
		fmt.Fprintf(cmd.OutOrStdout(), "Staged public Warpgate files in %s for %s. No service or ingress changed.\n", dir, cfg.Cluster.GatewayIP)
		return nil
	}}
	cmd.Flags().StringVar(&path, "config", "clusters/production.yaml", "Reviewed cluster configuration")
	cmd.Flags().StringVar(&caPath, "ca-file", "", "Public Kubernetes CA from isolated recovery (one PEM certificate)")
	cmd.Flags().StringVar(&dir, "output-dir", "", "New directory for the external host bundle")
	_ = cmd.MarkFlagRequired("ca-file")
	_ = cmd.MarkFlagRequired("output-dir")
	clusterCmd.AddCommand(cmd)
}

func stageGateway(dir string, ca []byte, gateway string) error {
	block, rest := pem.Decode(ca)
	if block == nil || block.Type != "CERTIFICATE" || len(block.Headers) > 0 || len(bytes.TrimSpace(rest)) != 0 || !bytes.HasPrefix(bytes.TrimSpace(ca), []byte("-----BEGIN CERTIFICATE-----")) {
		return fmt.Errorf("expected only a PEM CA certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil || !cert.IsCA {
		return fmt.Errorf("expected a Kubernetes CA certificate")
	}
	files := map[string][]byte{
		"kubernetes.crt": pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert.Raw}),
		"owner":          []byte(fmt.Sprintf("%x\n", sha256.Sum256(cert.Raw))),
		"gateway-ip":     []byte(gateway + "\n"),
	}
	entries, err := gatewayFiles.ReadDir("warpgate")
	if err != nil {
		return err
	}
	for _, entry := range entries {
		b, err := gatewayFiles.ReadFile("warpgate/" + entry.Name())
		if err != nil {
			return err
		}
		files[entry.Name()] = b
	}
	if err := os.Mkdir(dir, 0700); err != nil {
		return err
	}
	for name, data := range files {
		if err := writeConfigFile(filepath.Join(dir, name), data, false); err != nil {
			return err
		}
	}
	return nil
}
