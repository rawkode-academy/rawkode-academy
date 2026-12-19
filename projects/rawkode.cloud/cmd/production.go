package cmd

import (
	"context"
	"fmt"
	"net/netip"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/flux"
	"github.com/rawkode-academy/rawkode-cloud3/internal/scaleway"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"github.com/scaleway/scaleway-sdk-go/scw"
	"github.com/spf13/cobra"
)

func init() {
	for _, c := range []*cobra.Command{clusterCreateCmd, nodeAddCmd} {
		c.Flags().String("confirm-order", "", "Exact server name to order, e.g. production-control-plane-01")
	}
	clusterDeleteCmd.Flags().String("confirm-delete", "", "Exact environment to destroy")
	nodeRemoveCmd.Flags().String("confirm-delete", "", "Exact server name to destroy")
	etcdRestoreCmd.Flags().String("confirm-restore", "", "Exact environment to restore")
}

func confirmTarget(cmd *cobra.Command, flag, target string) error {
	value, err := cmd.Flags().GetString(flag)
	if err != nil || target == "" || value != target {
		return fmt.Errorf("operation requires --%s %s", flag, target)
	}
	return nil
}

func validateOrder(cmd *cobra.Command, cfg *config.Config, pool *config.NodePoolConfig, state *cluster.NodesState, name string, create bool) error {
	if err := validateSources(cfg); err != nil {
		return err
	}
	if err := confirmTarget(cmd, "confirm-order", name); err != nil {
		return err
	}
	if err := pool.OrderApproval.Validate(pool.BillingCycle); err != nil {
		return err
	}
	active, ready := 0, 0
	for _, n := range state.Nodes {
		if err := matchReservation(cfg, n.Name, n.PrivateIP); err != nil {
			return err
		}
		if create || n.Name == name {
			return fmt.Errorf("cluster already has server %s (%s), inspect inventory before ordering", n.Name, n.Status)
		}
		if n.Pool == pool.Name {
			active++
		}
		if n.Role == config.NodeTypeControlPlane && n.Status == cluster.NodeStatusReady {
			ready++
		}
	}
	if !create && ready == 0 {
		return fmt.Errorf("no ready control plane to join")
	}
	if cfg.Cluster.PrivateManagement {
		if !talos.ValidUplink(cfg.Cluster.PrivateUplink) {
			return fmt.Errorf("invalid privateUplink")
		}
		if active >= pool.DesiredSize() {
			return fmt.Errorf("pool %s is at its configured size %d", pool.Name, pool.DesiredSize())
		}
		if !flux.ValidDigest(cfg.Flux.OCIDigest) || cfg.Flux.OCIRepo == "" || cfg.Cluster.EffectiveFluxVersion() == "latest" {
			return fmt.Errorf("configure GitOps OCI repository, reviewed ociDigest and pinned Flux version before ordering")
		}
	}
	return scaleway.CheckOrderJournal(cfg.Scaleway.ProjectID, name)
}

func managementLink(ctx context.Context, cfg *config.Config, client *scaleway.Client, zone scw.Zone, id string) (scaleway.ManagementLink, error) {
	name, err := cfg.ScalewayPrivateNetworkName()
	if err != nil {
		return scaleway.ManagementLink{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, 5*time.Minute)
	defer cancel()
	for {
		links, err := scaleway.ManagementLinks(ctx, client, zone, cfg.Scaleway.ProjectID, name)
		if err != nil {
			return scaleway.ManagementLink{}, fmt.Errorf("private address inventory: %w", err)
		}
		if ip, ok := links[id]; ok {
			return ip, nil
		}
		select {
		case <-ctx.Done():
			return scaleway.ManagementLink{}, fmt.Errorf("server %s has no private IPv4 allocation: %w", id, ctx.Err())
		case <-time.After(5 * time.Second):
		}
	}
}

func managementEndpoint(cfg *config.Config, public, private string) (string, error) {
	if !cfg.Cluster.PrivateManagement {
		return public, nil
	}
	ip, err := netip.ParseAddr(private)
	if err != nil || !ip.Is4() || !ip.IsPrivate() {
		return "", fmt.Errorf("private management requires an RFC1918 IPv4 address")
	}
	return ip.String(), nil
}

func nodeManagementEndpoint(cfg *config.Config, node cluster.NodeState) string {
	if cfg.Cluster.PrivateManagement {
		return node.PrivateIP
	}
	return node.PublicIP
}

func privateBootstrap(cfg *config.Config, pool *config.NodePoolConfig, client *scaleway.Client, zone scw.Zone, expectedIP string) func(context.Context, string) (string, error) {
	if !cfg.Cluster.PrivateManagement {
		return nil
	}
	return func(ctx context.Context, serverID string) (string, error) {
		link, err := managementLink(ctx, cfg, client, zone, serverID)
		if err != nil {
			return "", err
		}
		if link.IP != expectedIP {
			return "", fmt.Errorf("private IP differs from reservation before install")
		}
		schematic, err := talos.PrivateSchematic(ctx, cfg.Cluster.PrivateUplink, link.VLAN)
		if err != nil {
			return "", err
		}
		return talos.BuildCloudInit(talos.PivotParams{TalosVersion: cfg.Cluster.TalosVersion, TalosSchematic: schematic, OSDisk: pool.Disks.OS, DataDisk: pool.Disks.Data, PrivateUplink: cfg.Cluster.PrivateUplink}), nil
	}
}
