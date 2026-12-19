package cmd

import (
	"bytes"
	"io"
	"os/exec"
	"reflect"
	"testing"

	core "k8s.io/api/core/v1"
	rbac "k8s.io/api/rbac/v1"
	"k8s.io/apimachinery/pkg/apis/meta/v1/unstructured"
	"k8s.io/apimachinery/pkg/runtime"
	utilyaml "k8s.io/apimachinery/pkg/util/yaml"
)

func TestWarpgateTarget(t *testing.T) {
	data, err := gatewayFiles.ReadFile("warpgate/resources.yaml")
	if err != nil {
		t.Fatal(err)
	}
	decoder := utilyaml.NewYAMLOrJSONDecoder(bytes.NewReader(data), 4096)
	for _, want := range []map[string]any{
		{"apiVersion": "warpgate/v1", "kind": "Role", "metadata": map[string]any{"name": "rawkode-cloud-observer"}, "spec": map[string]any{"is_default": false}},
		{"apiVersion": "warpgate/v1", "kind": "Target", "metadata": map[string]any{"name": gatewayTarget}, "spec": map[string]any{
			"roles": []any{"rawkode-cloud-observer"}, "ticket_requests_disabled": true,
			"options": map[string]any{"kubernetes": map[string]any{
				"cluster_url": "https://10.77.0.11:6443", "impersonation": "off",
				"tls":  map[string]any{"mode": "required", "verify": true},
				"auth": map[string]any{"kind": "token", "token": "secret://vault/kv/rawkode-cloud#observer"},
			}},
		}},
	} {
		var got map[string]any
		if err := decoder.Decode(&got); err != nil || !reflect.DeepEqual(got, want) {
			t.Fatalf("unexpected Warpgate resource or policy: %v", err)
		}
	}
	if err := decoder.Decode(&map[string]any{}); err != io.EOF {
		t.Fatal("unexpected gateway objects")
	}
}

func TestRenderedObserverPolicy(t *testing.T) {
	if _, err := exec.LookPath("kubectl"); err != nil {
		t.Skip("kubectl kustomize required")
	}
	data, err := exec.Command("kubectl", "kustomize", "../gitops").Output()
	if err != nil {
		t.Fatal(err)
	}
	decoder := utilyaml.NewYAMLOrJSONDecoder(bytes.NewReader(data), 4096)
	var account core.ServiceAccount
	var role rbac.ClusterRole
	var binding rbac.ClusterRoleBinding
	seen := map[string]bool{}
	for {
		var obj unstructured.Unstructured
		if err := decoder.Decode(&obj); err == io.EOF {
			break
		} else if err != nil {
			t.Fatal(err)
		}
		var target any
		switch obj.GetKind() {
		case "ServiceAccount":
			target = &account
		case "ClusterRole":
			target = &role
		case "ClusterRoleBinding":
			target = &binding
		case "Role", "RoleBinding", "Secret":
			t.Fatalf("unexpected %s", obj.GetKind())
		default:
			continue
		}
		if seen[obj.GetKind()] {
			t.Fatalf("duplicate %s", obj.GetKind())
		}
		seen[obj.GetKind()] = true
		if err := runtime.DefaultUnstructuredConverter.FromUnstructured(obj.Object, target); err != nil {
			t.Fatal(err)
		}
	}
	if account.Name != "observer" || account.Namespace != "warpgate-access" || account.AutomountServiceAccountToken == nil || *account.AutomountServiceAccountToken {
		t.Fatal("unexpected observer account")
	}
	if role.Name != "academy-observer" || role.AggregationRule != nil || binding.RoleRef != (rbac.RoleRef{APIGroup: rbac.GroupName, Kind: "ClusterRole", Name: role.Name}) ||
		!reflect.DeepEqual(binding.Subjects, []rbac.Subject{{Kind: "ServiceAccount", Name: account.Name, Namespace: account.Namespace}}) {
		t.Fatal("only the dedicated observer may be bound")
	}
	// Exact allowlist excludes Secrets, mutation, impersonation, exec, token
	// creation, port-forward, logs and proxy subresources.
	allowed := map[string]bool{"nodes": true, "namespaces": true, "pods": true, "services": true, "events": true, "persistentvolumeclaims": true, "daemonsets": true, "deployments": true, "replicasets": true, "statefulsets": true, "kustomizations": true, "helmreleases": true, "ocirepositories": true, "helmrepositories": true}
	for _, rule := range role.Rules {
		if !reflect.DeepEqual(rule.Verbs, []string{"get", "list", "watch"}) || len(rule.NonResourceURLs) != 0 {
			t.Fatalf("unexpected privileges: %v", rule)
		}
		for _, group := range rule.APIGroups {
			if group == "*" {
				t.Fatal("wildcard API group")
			}
		}
		for _, resource := range rule.Resources {
			if !allowed[resource] {
				t.Fatalf("unexpected resource %s", resource)
			}
			delete(allowed, resource)
		}
	}
	if len(allowed) > 0 {
		t.Fatalf("missing reads: %v", allowed)
	}
}
