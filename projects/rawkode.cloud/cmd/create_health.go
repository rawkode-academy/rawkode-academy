package cmd

import (
	"context"
	"fmt"
	"os"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cilium"
	"github.com/rawkode-academy/rawkode-cloud3/internal/externalsecrets"
	"github.com/rawkode-academy/rawkode-cloud3/internal/flux"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	core "k8s.io/api/core/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
	typedcore "k8s.io/client-go/kubernetes/typed/core/v1"
	"k8s.io/client-go/tools/clientcmd"
)

// The only retry loop here repeats authenticated reads. It never submits a
// machine config, requests bootstrap or initiates another server order.
func (a *productionCluster) verify(ctx context.Context, count int) error {
	ctx, cancel := context.WithTimeout(ctx, 15*time.Minute)
	defer cancel()
	got, err := a.inventory(ctx)
	if err != nil {
		return err
	}
	if got != count {
		return fmt.Errorf("expected %d verified Scaleway receipts, got %d", count, got)
	}
	want := memberAddresses(a.cfg, count)
	fmt.Fprintf(os.Stderr, "Waiting for %d healthy etcd voters, Ready nodes and Cilium agents.\n", count)
	for {
		probe, stop := context.WithTimeout(ctx, 45*time.Second)
		data, err := a.checkNodes(probe, want)
		stop()
		if err == nil {
			path, cleanup, err := writeTemporaryKubeconfig(data)
			if err != nil {
				return err
			}
			defer cleanup()
			if err := cilium.Status(ctx, path); err != nil {
				return err
			}
			if err := flux.Status(ctx, path, a.cfg.Flux.OCIRepo, a.cfg.Flux.OCIDigest); err != nil {
				return err
			}
			rest, err := clientcmd.RESTConfigFromKubeConfig(data)
			if err != nil {
				return err
			}
			return externalsecrets.Status(ctx, rest)
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("timed out waiting for %d members: %w", count, err)
		case <-time.After(10 * time.Second):
		}
	}
}

func (a *productionCluster) checkNodes(ctx context.Context, want map[string]string) ([]byte, error) {
	if err := talos.CheckVoters(ctx, a.assets.Talosconfig, want); err != nil {
		return nil, err
	}
	ip := a.cfg.NodePools[0].ReservedPrivateIPs[0]
	client, err := talos.NewClient(ip, a.assets.Talosconfig)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	data, err := client.Kubeconfig(ctx)
	if err != nil {
		return nil, err
	}
	data, err = rewriteKubeconfigServerIfNeeded(data, ip)
	if err != nil {
		return nil, err
	}
	rest, err := clientcmd.RESTConfigFromKubeConfig(data)
	if err != nil {
		return nil, err
	}
	if rest.Insecure || rest.Host != "https://"+ip+":6443" || len(rest.CAData) == 0 {
		return nil, fmt.Errorf("expected the verified private Kubernetes API")
	}
	api, err := typedcore.NewForConfig(rest)
	if err != nil {
		return nil, err
	}
	if _, err := api.RESTClient().Get().AbsPath("/readyz").DoRaw(ctx); err != nil {
		return nil, err
	}
	nodes, err := api.Nodes().List(ctx, metav1.ListOptions{})
	if err != nil {
		return nil, err
	}
	if err := verifyControlPlanes(want, nodes.Items); err != nil {
		return nil, err
	}
	pods, err := api.Pods("kube-system").List(ctx, metav1.ListOptions{LabelSelector: "k8s-app=cilium"})
	if err != nil {
		return nil, err
	}
	if err := verifyCiliumAgents(want, pods.Items); err != nil {
		return nil, err
	}
	return data, nil
}

func verifyCiliumAgents(want map[string]string, pods []core.Pod) error {
	ready := map[string]bool{}
	for _, pod := range pods {
		if pod.DeletionTimestamp != nil || pod.Status.Phase != core.PodRunning {
			continue
		}
		for _, c := range pod.Status.Conditions {
			if c.Type == core.PodReady && c.Status == core.ConditionTrue {
				ready[pod.Spec.NodeName] = true
			}
		}
	}
	for name := range want {
		if !ready[name] {
			return fmt.Errorf("no Ready Cilium agent on %s", name)
		}
	}
	return nil
}

func verifyControlPlanes(want map[string]string, nodes []core.Node) error {
	if len(nodes) != len(want) {
		return fmt.Errorf("expected %d Kubernetes nodes, found %d", len(want), len(nodes))
	}
	seen := map[string]bool{}
	for _, node := range nodes {
		ip, expected := want[node.Name]
		_, controlPlane := node.Labels["node-role.kubernetes.io/control-plane"]
		if !expected || seen[node.Name] || !controlPlane || node.DeletionTimestamp != nil || node.Spec.Unschedulable {
			return fmt.Errorf("unexpected or unschedulable control plane %s", node.Name)
		}
		seen[node.Name] = true
		address, ready := false, false
		for _, a := range node.Status.Addresses {
			if a.Type == core.NodeInternalIP && a.Address == ip {
				address = true
			}
		}
		for _, c := range node.Status.Conditions {
			if c.Type == core.NodeReady && c.Status == core.ConditionTrue {
				ready = true
			}
		}
		if !address || !ready {
			return fmt.Errorf("node %s is not Ready at %s", node.Name, ip)
		}
	}
	return nil
}
