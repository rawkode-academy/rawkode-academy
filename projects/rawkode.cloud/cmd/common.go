package cmd

import (
	"bytes"
	"context"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	clusterstate "github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/infisical"
	"github.com/rawkode-academy/rawkode-cloud3/internal/scaleway"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	baremetal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v1"
	scw "github.com/scaleway/scaleway-sdk-go/scw"
	"gopkg.in/yaml.v3"
)

const (
	defaultTalosNodeFQDNSuffix       = "rka.internal"
	defaultTalosAPINetbirdSubnet     = "100.64.0.0/10"
	envTalosAllowedSubnets           = "TALOS_API_ALLOWED_SUBNETS"
	infisicalNBSetupKeyPrimary       = "NB_SETUP_KEY"
	infisicalNBSetupKeyCompatibility = "NETBIRD_SETUP_KEY"
)

func loadConfigForClusterOrFile(clusterName, filePath string) (*config.Config, string, error) {
	resolved, err := resolveConfigPath(clusterName, filePath)
	if err != nil {
		return nil, "", err
	}

	cfg, err := config.Load(resolved)
	if err != nil {
		return nil, "", fmt.Errorf("load config %s: %w", resolved, err)
	}

	infClient, err := getOrCreateInfisicalClient(context.Background(), cfg)
	if err != nil {
		return nil, "", fmt.Errorf("create infisical client: %w", err)
	}
	if err := cfg.LoadRuntimeSecretsWithClient(context.Background(), infClient); err != nil {
		return nil, "", fmt.Errorf("load runtime secrets: %w", err)
	}

	return cfg, resolved, nil
}

func resolveConfigPath(clusterName, filePath string) (string, error) {
	if p := strings.TrimSpace(filePath); p != "" {
		if _, err := os.Stat(p); err != nil {
			return "", fmt.Errorf("config file %s: %w", p, err)
		}
		return p, nil
	}

	clusterName = strings.TrimSpace(clusterName)
	if clusterName == "" {
		return "", fmt.Errorf("either --file or --cluster is required")
	}

	candidates := []string{
		clusterName + ".yaml",
		filepath.Join("clusters", clusterName+".yaml"),
	}

	for _, candidate := range candidates {
		if _, err := os.Stat(candidate); err == nil {
			return candidate, nil
		}
	}

	return "", fmt.Errorf("could not find config for cluster %q (checked %s)", clusterName, strings.Join(candidates, ", "))
}

func loadNodeState(ctx context.Context, cfg *config.Config) (*clusterstate.NodesState, error) {
	if cfg == nil {
		return nil, fmt.Errorf("config is required")
	}

	accessKey, secretKey := cfg.ScalewayCredentials()
	scwClient, err := scaleway.NewClient(accessKey, secretKey, cfg.Scaleway.ProjectID, cfg.Scaleway.OrganizationID)
	if err != nil {
		return nil, fmt.Errorf("create scaleway client: %w", err)
	}

	now := time.Now().UTC()
	seen := map[string]struct{}{}
	nodes := make([]clusterstate.NodeState, 0, len(cfg.NodePools))
	for i := range cfg.NodePools {
		pool := &cfg.NodePools[i]
		zoneValue := strings.TrimSpace(pool.EffectiveZone())
		if zoneValue == "" {
			return nil, fmt.Errorf("node pool %q must define zone", pool.Name)
		}

		req := &baremetal.ListServersRequest{
			Zone: scw.Zone(zoneValue),
		}
		if projectID := strings.TrimSpace(cfg.Scaleway.ProjectID); projectID != "" {
			req.ProjectID = &projectID
		}

		resp, err := scwClient.Baremetal.ListServers(req, scw.WithAllPages(), scw.WithContext(ctx))
		if err != nil {
			return nil, fmt.Errorf("list scaleway servers for pool %q in zone %q: %w", pool.Name, zoneValue, err)
		}

		var links map[string]scaleway.ManagementLink
		if cfg.Cluster.PrivateManagement {
			for _, server := range resp.Servers {
				if server == nil || !serverBelongsToPool(cfg.Environment, pool, server.Name) {
					continue
				}
				name, err := cfg.ScalewayPrivateNetworkName()
				if err != nil {
					return nil, err
				}
				links, err = scaleway.ManagementLinks(ctx, scwClient, scw.Zone(zoneValue), cfg.Scaleway.ProjectID, name)
				if err != nil {
					return nil, err
				}
				break
			}
		}
		for _, server := range resp.Servers {
			if server == nil {
				continue
			}
			if cfg.Cluster.PrivateManagement {
				slot, ok := parsePooledNodeSlot(cfg.Environment, pool.Name, server.Name)
				if !ok || server.Name != pooledNodeName(cfg.Environment, pool.Name, slot) {
					continue
				}
			}
			if !serverBelongsToPool(cfg.Environment, pool, server.Name) {
				continue
			}
			if strings.TrimSpace(server.ID) == "" {
				continue
			}
			if _, exists := seen[server.ID]; exists {
				continue
			}
			seen[server.ID] = struct{}{}

			publicIP, privateIP := extractServerIPs(server)
			if cfg.Cluster.PrivateManagement {
				privateIP = links[server.ID].IP
			}
			status := nodeStatusFromServerStatus(server.Status)
			nodes = append(nodes, clusterstate.NodeState{
				Name:      strings.TrimSpace(server.Name),
				Role:      pool.EffectiveType(),
				Pool:      pool.Name,
				PublicIP:  publicIP,
				PrivateIP: privateIP,
				VLAN:      links[server.ID].VLAN,
				ServerID:  strings.TrimSpace(server.ID),
				Status:    status,
				CreatedAt: now,
				UpdatedAt: now,
			})
		}
	}

	return &clusterstate.NodesState{
		Environment: cfg.Environment,
		UpdatedAt:   now,
		Nodes:       nodes,
	}, nil
}

func serverBelongsToPool(environment string, pool *config.NodePoolConfig, nodeName string) bool {
	if pool == nil {
		return false
	}

	nodeName = strings.TrimSpace(nodeName)
	if nodeName == "" {
		return false
	}

	if _, ok := parsePooledNodeSlot(environment, pool.Name, nodeName); ok {
		return true
	}

	poolName := strings.TrimSpace(pool.Name)
	if poolName == "" {
		return false
	}

	prefixes := make([]string, 0, 2)
	if env := strings.TrimSpace(environment); env != "" {
		prefixes = append(prefixes, env+"-"+poolName+"-")
	}
	prefixes = append(prefixes, poolName+"-")

	for _, prefix := range prefixes {
		if strings.HasPrefix(nodeName, prefix) {
			return true
		}
	}

	return false
}

func nodeStatusFromServerStatus(status baremetal.ServerStatus) clusterstate.NodeStatus {
	switch status {
	case baremetal.ServerStatusReady:
		return clusterstate.NodeStatusReady
	case baremetal.ServerStatusDeleting:
		return clusterstate.NodeStatusDeleted
	case baremetal.ServerStatusError, baremetal.ServerStatusLocked, baremetal.ServerStatusOutOfStock:
		return clusterstate.NodeStatusFailed
	default:
		return clusterstate.NodeStatusProvisioning
	}
}

func findNodeByName(state *clusterstate.NodesState, name string) (*clusterstate.NodeState, bool) {
	for i := range state.Nodes {
		if state.Nodes[i].Name == name {
			return &state.Nodes[i], true
		}
	}
	return nil, false
}

func firstActiveNodeByRole(state *clusterstate.NodesState, role string) (*clusterstate.NodeState, error) {
	for i := range state.Nodes {
		node := &state.Nodes[i]
		if node.Role != role {
			continue
		}
		if node.Status == clusterstate.NodeStatusDeleted || node.Status == clusterstate.NodeStatusFailed {
			continue
		}
		if strings.TrimSpace(node.PublicIP) == "" && strings.TrimSpace(node.PrivateIP) == "" {
			continue
		}
		return node, nil
	}

	return nil, fmt.Errorf("no active %s node with reachable IP found in Scaleway inventory", role)
}

func loadTalosconfigFromInfisical(ctx context.Context, cfg *config.Config, client *infisical.Client) ([]byte, error) {
	for _, secretPath := range infisicalSecretPathReadCandidates(cfg) {
		value, err := client.GetSecret(ctx, cfg.Infisical.ProjectID, cfg.Infisical.Environment, secretPath, infisicalTalosConfigKey)
		if err != nil {
			if infisical.IsNotFound(err) {
				continue
			}
			return nil, fmt.Errorf("load %s from infisical path %s: %w", infisicalTalosConfigKey, secretPath, err)
		}
		if strings.TrimSpace(value) == "" {
			continue
		}
		if secretPath != infisicalSecretPathForCluster(cfg) {
			slog.Warn("using legacy infisical talosconfig path", "path", secretPath)
		}
		return []byte(value), nil
	}

	return nil, fmt.Errorf("%s was not found in infisical paths %s", infisicalTalosConfigKey, strings.Join(infisicalSecretPathReadCandidates(cfg), ", "))
}

func controlPlaneEndpointFromState(state *clusterstate.NodesState) (string, error) {
	node, err := firstActiveNodeByRole(state, config.NodeTypeControlPlane)
	if err != nil {
		return "", err
	}
	if privateIP := strings.TrimSpace(node.PrivateIP); privateIP != "" {
		return privateIP, nil
	}
	return node.PublicIP, nil
}

func infisicalSecretPathForCluster(cfg *config.Config) string {
	if cfg == nil {
		return ""
	}

	base := strings.TrimSpace(cfg.Infisical.SecretPath)
	switch base {
	case "":
		return ""
	case "/":
		return "/"
	default:
		return strings.TrimRight(base, "/")
	}
}

func legacyInfisicalSecretPathForCluster(cfg *config.Config) string {
	if cfg == nil {
		return ""
	}

	base := infisicalSecretPathForCluster(cfg)
	cluster := strings.TrimSpace(cfg.Environment)
	switch {
	case cluster == "":
		return base
	case base == "":
		return "/" + cluster
	case base == "/":
		return "/" + cluster
	default:
		return base + "/" + cluster
	}
}

func infisicalSecretPathReadCandidates(cfg *config.Config) []string {
	primary := infisicalSecretPathForCluster(cfg)
	legacy := legacyInfisicalSecretPathForCluster(cfg)

	candidates := make([]string, 0, 2)
	seen := map[string]struct{}{}
	for _, candidate := range []string{primary, legacy} {
		candidate = strings.TrimSpace(candidate)
		if candidate == "" {
			continue
		}
		if _, ok := seen[candidate]; ok {
			continue
		}
		seen[candidate] = struct{}{}
		candidates = append(candidates, candidate)
	}

	return candidates
}

func renderNodeTalosConfig(cfg *config.Config, machineConfig []byte, nodeName, nodeRole, privateIP string, vlan uint32) ([]byte, error) {
	subject := ""
	if cfg != nil {
		subject = cfg.Cluster.AcademySubject
	}
	if cfg == nil || !cfg.Cluster.PrivateManagement {
		privateIP = ""
	} else if _, err := managementEndpoint(cfg, "", privateIP); err != nil {
		return nil, err
	}
	out, err := talos.RenderNode(machineConfig, nodeName, nodeTalosCertSANs(nodeName), nodeRole == config.NodeTypeControlPlane, cfg != nil && cfg.MayastorEnabled(), subject, privateIP)
	if err != nil || privateIP == "" {
		return out, err
	}
	return talos.WithPrivateNetwork(out, cfg.Cluster.PrivateUplink, vlan)
}

func nodeTalosCertSANs(nodeName string) []string {
	nodeName = strings.TrimSpace(nodeName)
	if nodeName == "" {
		return nil
	}

	suffix := strings.TrimSpace(os.Getenv("TALOS_NODE_FQDN_SUFFIX"))
	if suffix == "" {
		suffix = defaultTalosNodeFQDNSuffix
	}
	suffix = strings.Trim(strings.TrimSpace(suffix), ".")

	sans := []string{nodeName}
	if suffix != "" && !strings.Contains(nodeName, ".") {
		sans = append(sans, nodeName+"."+suffix)
	}

	return sans
}

func netbirdSetupKeyLookupTargets(cfg *config.Config, secretPathOverride, secretKeyOverride string) (string, []string) {
	secretPath := strings.TrimSpace(secretPathOverride)
	if secretPath == "" && cfg != nil {
		secretPath = strings.TrimSpace(cfg.Infisical.NetbirdSecretPath)
	}
	if secretPath == "" && cfg != nil {
		secretPath = strings.TrimSpace(cfg.Infisical.SecretPath)
	}
	if secretPath == "" {
		secretPath = infisicalSecretPathForCluster(cfg)
	}

	secretKey := strings.TrimSpace(secretKeyOverride)
	if secretKey == "" && cfg != nil {
		secretKey = strings.TrimSpace(cfg.Infisical.NetbirdSecretKey)
	}
	if secretKey != "" {
		return secretPath, []string{secretKey}
	}

	return secretPath, []string{infisicalNBSetupKeyPrimary, infisicalNBSetupKeyCompatibility}
}

func loadOptionalNetbirdSetupKeyFromInfisicalWithOverrides(
	ctx context.Context,
	cfg *config.Config,
	client *infisical.Client,
	secretPathOverride,
	secretKeyOverride string,
) (string, error) {
	secretPath, keyCandidates := netbirdSetupKeyLookupTargets(cfg, secretPathOverride, secretKeyOverride)
	all, err := client.GetSecrets(ctx, cfg.Infisical.ProjectID, cfg.Infisical.Environment, secretPath)
	if err != nil {
		return "", fmt.Errorf("load infisical secrets: %w", err)
	}

	for _, key := range keyCandidates {
		if value := strings.TrimSpace(all[key]); value != "" {
			return value, nil
		}
	}

	return "", nil
}

func loadOptionalNetbirdSetupKeyFromInfisical(ctx context.Context, cfg *config.Config, client *infisical.Client) (string, error) {
	return loadOptionalNetbirdSetupKeyFromInfisicalWithOverrides(ctx, cfg, client, "", "")
}

func appendNetbirdExtensionServiceConfig(machineConfig []byte, setupKey string) ([]byte, error) {
	setupKey = strings.TrimSpace(setupKey)
	if setupKey == "" {
		return machineConfig, nil
	}

	doc := map[string]any{
		"apiVersion": "v1alpha1",
		"kind":       "ExtensionServiceConfig",
		"name":       "netbird",
		"environment": []string{
			"NB_SETUP_KEY=" + setupKey,
		},
	}
	rawDoc, err := yaml.Marshal(doc)
	if err != nil {
		return nil, fmt.Errorf("encode netbird extension service config: %w", err)
	}

	return appendTalosConfigDocuments(machineConfig, rawDoc)
}

func appendTalosAPIIngressRestriction(machineConfig []byte, allowedSubnets []string) ([]byte, error) {
	return appendIngressRule(machineConfig, allowedSubnets, []int{50000}, "ingress-apid")
}

func appendIngressRule(machineConfig []byte, allowedSubnets []string, ports []int, name string) ([]byte, error) {
	allowedSubnets = normalizeNonEmptyStrings(allowedSubnets...)
	if len(allowedSubnets) == 0 {
		return machineConfig, nil
	}

	ingress := make([]map[string]string, 0, len(allowedSubnets))
	for _, subnet := range allowedSubnets {
		ingress = append(ingress, map[string]string{"subnet": subnet})
	}

	doc := map[string]any{
		"apiVersion": "v1alpha1",
		"kind":       "NetworkRuleConfig",
		"name":       name,
		"portSelector": map[string]any{
			"ports":    ports,
			"protocol": "tcp",
		},
		"ingress": ingress,
	}
	rawDoc, err := yaml.Marshal(doc)
	if err != nil {
		return nil, fmt.Errorf("encode Talos API network rule config: %w", err)
	}

	return appendTalosConfigDocuments(machineConfig, rawDoc)
}

func talosAPIAllowedSubnets() []string {
	if configured := strings.TrimSpace(os.Getenv(envTalosAllowedSubnets)); configured != "" {
		parts := strings.Split(configured, ",")
		return normalizeNonEmptyStrings(parts...)
	}

	return []string{defaultTalosAPINetbirdSubnet}
}

func appendTalosConfigDocuments(machineConfig []byte, docs ...[]byte) ([]byte, error) {
	base := bytes.TrimSpace(machineConfig)
	if len(base) == 0 {
		return nil, fmt.Errorf("machine config is required")
	}

	var out bytes.Buffer
	out.Write(base)
	for _, doc := range docs {
		trimmed := bytes.TrimSpace(doc)
		if len(trimmed) == 0 {
			continue
		}

		out.WriteString("\n---\n")
		out.Write(trimmed)
	}
	out.WriteByte('\n')

	return out.Bytes(), nil
}

func normalizeNonEmptyStrings(values ...string) []string {
	seen := make(map[string]struct{}, len(values))
	out := make([]string, 0, len(values))
	for _, value := range values {
		trimmed := strings.TrimSpace(value)
		if trimmed == "" {
			continue
		}
		if _, exists := seen[trimmed]; exists {
			continue
		}

		seen[trimmed] = struct{}{}
		out = append(out, trimmed)
	}

	return out
}

func pooledNodeName(environment, poolName string, slot int) string {
	namePrefix := strings.TrimSpace(poolName)
	if env := strings.TrimSpace(environment); env != "" {
		namePrefix = env + "-" + namePrefix
	}

	return fmt.Sprintf("%s-%02d", namePrefix, slot)
}

func parsePooledNodeSlot(environment, poolName, nodeName string) (int, bool) {
	nodeName = strings.TrimSpace(nodeName)
	poolName = strings.TrimSpace(poolName)

	prefixes := make([]string, 0, 2)
	if env := strings.TrimSpace(environment); env != "" {
		prefixes = append(prefixes, env+"-"+poolName+"-")
	}
	// Backward compatibility for existing nodes named as "<pool>-NN".
	prefixes = append(prefixes, poolName+"-")

	for _, prefix := range prefixes {
		if !strings.HasPrefix(nodeName, prefix) {
			continue
		}

		suffix := strings.TrimPrefix(nodeName, prefix)
		if len(suffix) != 2 {
			continue
		}

		slot, err := strconv.Atoi(suffix)
		if err == nil && slot > 0 {
			return slot, true
		}
	}

	return 0, false
}

func controlPlaneNodeName(environment, poolName string, slot int) string {
	return pooledNodeName(environment, poolName, slot)
}

func parseControlPlaneSlot(environment, poolName, nodeName string) (int, bool) {
	return parsePooledNodeSlot(environment, poolName, nodeName)
}

func controlPlaneReservedIPForSlot(pool *config.NodePoolConfig, slot int) (string, error) {
	if pool == nil {
		return "", fmt.Errorf("node pool is required")
	}

	if len(pool.ReservedPrivateIPs) == 0 {
		return "", nil
	}

	if slot <= 0 || slot > len(pool.ReservedPrivateIPs) {
		return "", fmt.Errorf(
			"control-plane slot %d exceeds reservedPrivateIPs for pool %q (defined=%d)",
			slot, pool.Name, len(pool.ReservedPrivateIPs),
		)
	}

	return strings.TrimSpace(pool.ReservedPrivateIPs[slot-1]), nil
}

func nextNodePoolSlot(state *clusterstate.NodesState, environment, poolName, role string) int {
	occupied := make(map[int]struct{})
	unknownNamedNodes := 0

	for _, node := range state.Nodes {
		if node.Pool != poolName {
			continue
		}
		if strings.TrimSpace(role) != "" && node.Role != role {
			continue
		}
		if node.Status == clusterstate.NodeStatusDeleted {
			continue
		}
		slot, ok := parsePooledNodeSlot(environment, poolName, node.Name)
		if !ok {
			unknownNamedNodes++
			continue
		}
		occupied[slot] = struct{}{}
	}

	for slot := 1; slot <= 99 && unknownNamedNodes > 0; slot++ {
		if _, used := occupied[slot]; used {
			continue
		}
		occupied[slot] = struct{}{}
		unknownNamedNodes--
	}

	for slot := 1; slot <= 99; slot++ {
		if _, used := occupied[slot]; !used {
			return slot
		}
	}

	return 100
}

func nextControlPlaneSlot(state *clusterstate.NodesState, environment, poolName string) int {
	return nextNodePoolSlot(state, environment, poolName, config.NodeTypeControlPlane)
}
