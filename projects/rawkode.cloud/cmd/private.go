package cmd

import (
	"bufio"
	"context"
	"fmt"
	"net/netip"
	"os"
	"strings"

	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
)

// IPs here are the exact post-routing sources seen at each node. A subnet or
// shared NAT would collapse the gateway and recovery trust boundaries.
func validateSources(cfg *config.Config) error {
	if !cfg.Cluster.PrivateManagement {
		return fmt.Errorf("privateManagement required before ordering")
	}
	seen := map[string]bool{}
	check := func(label, value string) error {
		a, err := netip.ParseAddr(value)
		if err != nil || !a.Is4() || !a.IsPrivate() || a.As4()[3] == 0 || a.As4()[3] == 255 ||
			netip.MustParsePrefix("10.244.0.0/16").Contains(a) || netip.MustParsePrefix("10.96.0.0/12").Contains(a) || seen[value] {
			return fmt.Errorf("%s requires a distinct reviewed RFC1918 IPv4 host outside pod and service networks", label)
		}
		seen[value] = true
		return nil
	}
	if err := check("cluster.gatewayIP", cfg.Cluster.GatewayIP); err != nil {
		return err
	}
	if err := check("cluster.recoveryIP", cfg.Cluster.RecoveryIP); err != nil {
		return err
	}
	control, err := cfg.FirstNodePoolByType(config.NodeTypeControlPlane)
	if err != nil {
		return err
	}
	for _, pool := range cfg.NodePools {
		if len(pool.ReservedPrivateIPs) != pool.DesiredSize() {
			return fmt.Errorf("reserve one private IP per member in pool %s", pool.Name)
		}
		for _, ip := range pool.ReservedPrivateIPs {
			if err := check(pool.Name+".reservedPrivateIPs", ip); err != nil {
				return err
			}
		}
	}
	if cfg.Environment == "production" && control.ReservedPrivateIPs[0] != "10.77.0.11" {
		return fmt.Errorf("Warpgate requires the reviewed production API at 10.77.0.11")
	}
	return nil
}

func matchReservation(cfg *config.Config, name, ip string) error {
	for _, p := range cfg.NodePools {
		for i, reserved := range p.ReservedPrivateIPs {
			if name == pooledNodeName(cfg.Environment, p.Name, i+1) && reserved == ip && ip != "" {
				return nil
			}
		}
	}
	return fmt.Errorf("private address for %s does not match its approved slot", name)
}

// Apply on first boot, every join and every subsequent machine render.
func appendManagement(data []byte, cfg *config.Config) ([]byte, error) {
	if err := validateSources(cfg); err != nil {
		return nil, err
	}
	var members, controlPlanes []string
	for _, p := range cfg.NodePools {
		for _, ip := range p.ReservedPrivateIPs {
			members = append(members, ip+"/32")
			if p.EffectiveType() == config.NodeTypeControlPlane {
				controlPlanes = append(controlPlanes, ip+"/32")
			}
		}
	}
	recovery := cfg.Cluster.RecoveryIP + "/32"
	api := append(members, cfg.Cluster.GatewayIP+"/32", recovery)
	data, err := appendTalosConfigDocuments(data, []byte("apiVersion: v1alpha1\nkind: NetworkDefaultActionConfig\ningress: block"))
	if err != nil {
		return nil, err
	}
	for _, rule := range []struct {
		name, protocol string
		ports          []int
		sources        []string
	}{
		{"kubernetes", "tcp", []int{6443}, api},
		{"talos-recovery", "tcp", []int{50000}, []string{recovery}},
		{"members", "tcp", []int{50001, 10250}, members},
		{"etcd", "tcp", []int{2379, 2380}, controlPlanes},
		{"cilium-health", "tcp", []int{4240, 4244}, members},
		{"cilium-vxlan", "udp", []int{8472}, members},
	} {
		data, err = appendIngressRule(data, rule.sources, rule.ports, rule.protocol, rule.name)
		if err != nil {
			return nil, err
		}
	}
	return data, nil
}

func prepareInstaller(ctx context.Context, cfg *config.Config) error {
	if !cfg.Cluster.PrivateManagement {
		return nil
	}
	if cfg.Cluster.TalosSchematic != "" {
		return fmt.Errorf("remove legacy talosSchematic override before using the reviewed private installer")
	}
	id, err := talos.InstallerSchematic(ctx)
	if err != nil {
		return fmt.Errorf("register installer schematic: %w", err)
	}
	cfg.Cluster.TalosSchematic = id
	return nil
}

func maintenanceClient(name, id, address string) (*talos.Client, error) {
	// The unauthenticated readiness probe is never a source of trust.
	fmt.Fprintf(os.Stderr, "Enter the Talos SPKI fingerprint from the independently verified console of %s (server %s, %s): ", name, id, address)
	line, err := bufio.NewReader(os.Stdin).ReadString('\n')
	if err != nil {
		return nil, fmt.Errorf("console fingerprint required before sending machine credentials: %w", err)
	}
	return talos.NewMaintenanceClient(address, strings.TrimSpace(line))
}
