package cmd

import (
	"context"
	"fmt"
	"net/netip"
	"strings"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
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
	if err := confirmTarget(cmd, "confirm-order", name); err != nil {
		return err
	}
	active, ready := 0, 0
	for _, n := range state.Nodes {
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
		if cfg.Cluster.AcademySubject == "" || cfg.Flux.OCIRepo == "" || cfg.Cluster.EffectiveFluxVersion() == "latest" {
			return fmt.Errorf("configure Academy subject, GitOps OCI repository and pinned Flux version before ordering")
		}
	}
	return nil
}

func requireManagementKey(cfg *config.Config, key string) error {
	if cfg.Cluster.PrivateManagement && strings.TrimSpace(key) == "" {
		return fmt.Errorf("private management requires a NetBird setup key in Infisical")
	}
	return nil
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
		return managementDNS(node.Name)
	}
	return node.PublicIP
}

func managementDNS(name string) string {
	names := nodeTalosCertSANs(name)
	return names[len(names)-1]
}

// Keep the same policy on bootstrap, joins and upgrade re-renders. Node
// traffic stays on the VPC. The NetBird ACL governs operator device access.
func appendManagement(configYAML []byte, cfg *config.Config, key string) ([]byte, error) {
	if err := requireManagementKey(cfg, key); err != nil {
		return nil, err
	}
	result, err := appendNetbirdExtensionServiceConfig(configYAML, key)
	if err != nil || !cfg.Cluster.PrivateManagement {
		return result, err
	}
	subnets := []string{defaultTalosAPINetbirdSubnet, "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"}
	return appendIngressRule(result, subnets, []int{50000, 50001, 6443, 2379, 2380, 10250}, "ingress-management")
}

func privateBootstrap(cfg *config.Config, pool *config.NodePoolConfig, client *scaleway.Client, zone scw.Zone) func(context.Context, string) (string, error) {
	if !cfg.Cluster.PrivateManagement {
		return nil
	}
	return func(ctx context.Context, serverID string) (string, error) {
		link, err := managementLink(ctx, cfg, client, zone, serverID)
		if err != nil {
			return "", err
		}
		schematic, err := talos.PrivateSchematic(ctx, cfg.Cluster.TalosSchematic, cfg.Cluster.PrivateUplink, link.VLAN)
		if err != nil {
			return "", err
		}
		return talos.BuildCloudInit(talos.PivotParams{TalosVersion: cfg.Cluster.TalosVersion, TalosSchematic: schematic, OSDisk: pool.Disks.OS, DataDisk: pool.Disks.Data, PrivateUplink: cfg.Cluster.PrivateUplink}), nil
	}
}
