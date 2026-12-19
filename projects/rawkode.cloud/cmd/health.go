package cmd

import (
	"context"
	"fmt"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cilium"
	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/flux"
	core "k8s.io/api/core/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
	typedcore "k8s.io/client-go/kubernetes/typed/core/v1"
	"k8s.io/client-go/tools/clientcmd"
)

// Check provider membership as well as Kubernetes readiness. The first node
// completing bootstrap is not proof that the intended topology is healthy.
func checkMembers(cfg *config.Config, state *cluster.NodesState, nodes []core.Node) error {
	members := make(map[string]cluster.NodeState)
	for _, n := range state.Nodes {
		if n.Status != cluster.NodeStatusReady {
			return fmt.Errorf("server %s is %s", n.Name, n.Status)
		}
		if _, ok := members[n.Name]; ok {
			return fmt.Errorf("duplicate server name %s", n.Name)
		}
		members[n.Name] = n
	}
	ready := map[string]bool{}
	for _, n := range nodes {
		for _, c := range n.Status.Conditions {
			if c.Type == core.NodeReady && c.Status == core.ConditionTrue && n.DeletionTimestamp == nil {
				ready[n.Name] = true
			}
		}
	}
	for _, p := range cfg.NodePools {
		for slot := 1; slot <= p.DesiredSize(); slot++ {
			name := pooledNodeName(cfg.Environment, p.Name, slot)
			if _, ok := members[name]; !ok {
				return fmt.Errorf("%s missing from Scaleway", name)
			}
			if !ready[name] {
				return fmt.Errorf("%s missing or not Ready in Kubernetes", name)
			}
			delete(members, name)
		}
	}
	if len(members) > 0 {
		return fmt.Errorf("%d extra managed servers", len(members))
	}
	return nil
}

func liveStatus(ctx context.Context, path string) error {
	ctx, cancel := context.WithTimeout(ctx, 8*time.Minute)
	defer cancel()
	cfg, _, err := loadConfigForClusterOrFile("", path)
	if err != nil {
		return err
	}
	inventory, err := loadNodeState(ctx, cfg)
	if err != nil {
		return err
	}
	for _, node := range inventory.Nodes {
		fmt.Printf("%s  %s  %s\n", node.Name, node.Status, node.PrivateIP)
	}
	if len(inventory.Nodes) == 0 {
		return fmt.Errorf("no Scaleway servers for %s", cfg.Environment)
	}
	materials, err := buildClusterAccessMaterials(ctx, "", path)
	if err != nil {
		return err
	}
	temp, cleanup, err := writeTemporaryKubeconfig(materials.KubeconfigYAML)
	if err != nil {
		return err
	}
	defer cleanup()
	rest, err := clientcmd.RESTConfigFromKubeConfig(materials.KubeconfigYAML)
	if err != nil {
		return err
	}
	api, err := typedcore.NewForConfig(rest)
	if err != nil {
		return err
	}
	nodes, err := api.Nodes().List(ctx, metav1.ListOptions{})
	if err != nil {
		return err
	}
	if err := checkMembers(cfg, inventory, nodes.Items); err != nil {
		return err
	}
	if err := cilium.Status(ctx, temp); err != nil {
		return err
	}
	if err := flux.Status(ctx, temp, cfg.Flux.OCIRepo, cfg.Flux.OCIDigest); err != nil {
		return err
	}
	fmt.Println("Scaleway membership, Kubernetes nodes, Cilium and Flux checked")
	return nil
}
