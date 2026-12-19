package cmd

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/flux"
	"github.com/rawkode-academy/rawkode-cloud3/internal/scaleway"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"golang.org/x/term"
)

// Report site inputs together before authenticating, generating PKI or
// touching the network. Never infer a trusted host from DNS or a spare IP.
func productionInputs(cfg *config.Config, path string) error {
	var issues []string
	check := func(ok bool, msg string) {
		if !ok {
			issues = append(issues, msg)
		}
	}
	if cfg.Cluster.GatewayIP == "" {
		issues = append(issues, "cluster.gatewayIP = private source IPv4 of the external Warpgate host (6443 only)")
	}
	if cfg.Cluster.RecoveryIP == "" {
		issues = append(issues, "cluster.recoveryIP = private source IPv4 of the independent recovery host (6443 and 50000)")
	}
	if cfg.Cluster.GatewayIP != "" && cfg.Cluster.RecoveryIP != "" {
		if err := validateSources(cfg); err != nil {
			issues = append(issues, err.Error())
		}
	}
	check(cfg.Cluster.PrivateManagement && talos.ValidUplink(cfg.Cluster.PrivateUplink) && cfg.Cluster.TalosSchematic == "", "require private management, a valid uplink and no custom Talos schematic")
	check(flux.ValidDigest(cfg.Flux.OCIDigest) && cfg.Flux.OCIRepo == "oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform", "flux.ociDigest and reviewed cloud-platform repository required")
	check(cfg.Cluster.TalosVersion == "v1.13.14" && cfg.Cluster.KubernetesVersion == "v1.36.8" && cfg.Cluster.CiliumVersion == "v1.20.6" && cfg.Cluster.FluxVersion == "v2.10.2" && !cfg.MayastorEnabled() && !cfg.Cluster.EffectiveControlPlaneTaints(), "use the reviewed production versions and schedulable control planes")
	if len(cfg.NodePools) != 1 {
		issues = append(issues, "production requires exactly one control-plane pool")
	} else {
		p := cfg.NodePools[0]
		check(p.Name == "control-plane" && p.Type == "control-plane" && p.Size == 3 && p.Zone == "fr-par-1" && p.Offer == "EM-A610R-NVMe" && p.BillingCycle == "monthly" && len(p.ReservedPrivateIPs) == p.Size, "expected 3 monthly EM-A610R-NVMe control planes in fr-par-1 with one reservation each")
		check(p.Disks.OS == "/dev/nvme0n1" && p.Disks.Data == "/dev/nvme1n1", "confirm reviewed disks /dev/nvme0n1 and /dev/nvme1n1")
		if err := p.OrderApproval.Validate(p.BillingCycle); err != nil {
			issues = append(issues, "nodePools[0].orderApproval needs offerID, privateNetworkOptionID, optionMode (paid/included), commitment (one_month), maxMonthlyCents, maxSetupCents and sshKeyID")
		}
	}
	check(cfg.Infisical.SiteURL != "" && cfg.Infisical.Environment == "production" && cfg.Infisical.ProjectID != "" && cfg.Infisical.ProjectSlug != "" && cfg.Infisical.SecretPath != "", "verify the production Infisical project and secret path")
	check(cfg.Infisical.ClientID != "" && cfg.Infisical.ClientSecret != "", "provide INFISICAL_CLIENT_ID and INFISICAL_CLIENT_SECRET via your secret manager")
	if err := scaleway.CheckAuthority(cfg.Scaleway.ProjectID); err != nil {
		issues = append(issues, err.Error())
	}
	if len(issues) > 0 {
		return fmt.Errorf("production prerequisites for %s (no orders placed):\n  - %s\nSee README.md, Operator prerequisites. Use only approved addresses as seen by the nodes. Recheck with rkc cluster create -e production --plan", path, strings.Join(issues, "\n  - "))
	}
	return nil
}

// Only a contiguous, provider-ready prefix is eligible for verification.
// It still needs matching receipts, mTLS, etcd membership and Kubernetes.
func existingCount(cfg *config.Config, state *cluster.NodesState) (int, error) {
	p := cfg.NodePools[0]
	want := memberAddresses(cfg, len(p.ReservedPrivateIPs))
	seen := map[string]bool{}
	for _, n := range state.Nodes {
		if n.Status != cluster.NodeStatusReady || n.Role != config.NodeTypeControlPlane || n.Pool != p.Name || n.ServerID == "" || seen[n.Name] || n.PrivateIP == "" || want[n.Name] != n.PrivateIP {
			return 0, fmt.Errorf("unverified existing server %s: inspect inventory before continuing", n.Name)
		}
		seen[n.Name] = true
	}
	for n := range memberAddresses(cfg, len(seen)) {
		if !seen[n] {
			return 0, fmt.Errorf("inventory gap at %s: do not reinitialize", n)
		}
	}
	return len(seen), nil
}

func memberAddresses(cfg *config.Config, count int) map[string]string {
	p := cfg.NodePools[0]
	want := map[string]string{}
	for i, ip := range p.ReservedPrivateIPs[:count] {
		want[pooledNodeName(cfg.Environment, p.Name, i+1)] = ip
	}
	return want
}

type plannedNode struct {
	params         scaleway.ProvisionParams
	monthly, setup int64 // provider prices in nano-EUR
	reservation    string
}

// Keep approval and execution in one process. No shell, token in argv or
// manufactured per-server confirmations. Only live reads are retried.
type clusterActions interface {
	verify(context.Context, int) error
	review(context.Context, int) (plannedNode, error)
	prepare(context.Context, bool) error
	install(context.Context, plannedNode) error
	bootstrap(context.Context) error
}

func runProductionPlan(ctx context.Context, cfg *config.Config, existing int, actions clusterActions, preview bool, out io.Writer, approve func(string) error) error {
	p := cfg.NodePools[0]
	if existing < 0 || existing > p.Size {
		return fmt.Errorf("invalid existing inventory")
	}
	if existing > 0 {
		fmt.Fprintf(out, "Checking %d existing members before continuing.\n", existing)
		if err := actions.verify(ctx, existing); err != nil {
			return fmt.Errorf("existing cluster not verified, refusing reinitialization: %w", err)
		}
	}
	if existing == p.Size {
		fmt.Fprintf(out, "All %d control planes verified. No orders or changes.\n", p.Size)
		return nil
	}
	var orders []plannedNode
	var monthly, setup int64
	reservations := map[string]bool{}
	fmt.Fprintf(out, "Scaleway project %s, %s, %s, monthly, commitment one_month\n", cfg.Scaleway.ProjectID, p.Zone, p.Offer)
	fmt.Fprintf(out, "Private API via Warpgate %s, independent recovery %s, Flux %s\n", cfg.Cluster.GatewayIP, cfg.Cluster.RecoveryIP, cfg.Flux.OCIDigest)
	for i := existing; i < p.Size; i++ {
		item, err := actions.review(ctx, i)
		if err != nil {
			return fmt.Errorf("review slot %d: %w", i+1, err)
		}
		if item.params.Name != pooledNodeName(cfg.Environment, p.Name, i+1) || item.params.PrivateNetworkReservedIP != p.ReservedPrivateIPs[i] ||
			item.reservation == "" || reservations[item.reservation] || item.monthly <= 0 || item.setup < 0 ||
			item.monthly > int64(*p.OrderApproval.MaxMonthlyCents)*10_000_000 || item.setup > int64(*p.OrderApproval.MaxSetupCents)*10_000_000 {
			return fmt.Errorf("unapproved slot, duplicate reservation or over-budget quote at slot %d", i+1)
		}
		reservations[item.reservation] = true
		orders = append(orders, item)
		monthly += item.monthly
		setup += item.setup
		fmt.Fprintf(out, "  %s  %s  IPAM %s  EUR %s/month + %s setup\n", item.params.Name, item.params.PrivateNetworkReservedIP, item.reservation, eur(item.monthly), eur(item.setup))
	}
	a := p.OrderApproval
	fmt.Fprintf(out, "Offer %s, network option %s (%s), SSH key %s\n", a.OfferID, a.PrivateNetworkOptionID, a.OptionMode, a.SSHKeyID)
	fmt.Fprintf(out, "New orders: %d. EUR %s/month + EUR %s setup before taxes. Per-server caps: %d monthly and %d setup cents.\n", len(orders), eur(monthly), eur(setup), *a.MaxMonthlyCents, *a.MaxSetupCents)
	fmt.Fprintf(out, "Wipes %s and clears %s on each new server. Verify first-boot isolation and console access before approving.\n", p.Disks.OS, p.Disks.Data)
	if preview {
		fmt.Fprintln(out, "Read-only plan. No orders placed.")
		return nil
	}
	if err := approve(fmt.Sprintf("order %d for production", len(orders))); err != nil {
		return err
	}
	if err := actions.prepare(ctx, existing == 0); err != nil {
		return err
	}
	for j, item := range orders {
		if err := ctx.Err(); err != nil {
			return err
		}
		if err := actions.install(ctx, item); err != nil {
			return fmt.Errorf("%s: stop and inspect order and installation state: %w", item.params.Name, err)
		}
		if existing+j == 0 {
			if err := actions.bootstrap(ctx); err != nil {
				return fmt.Errorf("first member bootstrap stopped: %w", err)
			}
		}
		if err := actions.verify(ctx, existing+j+1); err != nil {
			return fmt.Errorf("%s is not verified, stopping before further orders: %w", item.params.Name, err)
		}
		fmt.Fprintf(out, "%d/%d control planes verified (Scaleway, etcd, Kubernetes Ready, Cilium, Flux and External Secrets).\n", existing+j+1, p.Size)
	}
	return nil
}

func eur(n int64) string {
	fraction := strings.TrimRight(fmt.Sprintf("%09d", n%1_000_000_000), "0")
	for len(fraction) < 2 {
		fraction += "0"
	}
	return fmt.Sprintf("%d.%s", n/1_000_000_000, fraction)
}

func confirmCluster(in io.Reader, out io.Writer, terminal bool, phrase string) error {
	if !terminal {
		return errors.New("cluster approval and console pins require an interactive terminal, no orders placed")
	}
	fmt.Fprintf(out, "To approve this plan, type %q: ", phrase)
	line, err := bufio.NewReader(in).ReadString('\n')
	if err != nil || strings.TrimSuffix(strings.TrimSuffix(line, "\n"), "\r") != phrase {
		return errors.New("plan was not approved, no orders placed")
	}
	return nil
}

func createProduction(ctx context.Context, cfg *config.Config, path string, preview bool) error {
	if err := productionInputs(cfg, path); err != nil {
		return err
	}
	unlock, err := scaleway.LockAuthority(cfg.Scaleway.ProjectID)
	if err != nil {
		return err
	}
	defer unlock()
	ctx, cancel := context.WithTimeout(ctx, 9*time.Hour)
	defer cancel()
	actions, count, err := inspectProduction(ctx, cfg)
	if err != nil {
		return err
	}
	return runProductionPlan(ctx, cfg, count, actions, preview, os.Stderr, func(phrase string) error {
		return confirmCluster(os.Stdin, os.Stderr, term.IsTerminal(int(os.Stdin.Fd())), phrase)
	})
}
