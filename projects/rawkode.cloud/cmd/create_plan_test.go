package cmd

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"strings"
	"testing"

	"github.com/rawkode-academy/rawkode-cloud3/internal/cluster"
	"github.com/rawkode-academy/rawkode-cloud3/internal/scaleway"
	core "k8s.io/api/core/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
)

type planFixture struct {
	events []string
	fail   string
}

func (f *planFixture) event(name string) error {
	f.events = append(f.events, name)
	if name == f.fail {
		return errors.New("interrupted")
	}
	return nil
}
func (f *planFixture) review(_ context.Context, i int) (plannedNode, error) {
	n := plannedNode{
		params:      scaleway.ProvisionParams{Name: fmt.Sprintf("production-control-plane-%02d", i+1), PrivateNetworkReservedIP: fmt.Sprintf("10.77.0.%d", i+11)},
		reservation: fmt.Sprint(i + 1), monthly: 39_990_000_000,
	}
	if i == 2 {
		switch f.fail {
		case "collision":
			n.reservation = "1"
		case "price":
			n.monthly++
		case "fee":
			n.setup++
		case "address":
			n.params.PrivateNetworkReservedIP = "10.77.0.12"
		}
	}
	return n, f.event(fmt.Sprintf("review%d", i+1))
}
func (f *planFixture) verify(_ context.Context, n int) error {
	return f.event(fmt.Sprintf("check%d", n))
}
func (f *planFixture) prepare(_ context.Context, fresh bool) error {
	return f.event(fmt.Sprintf("prepare%t", fresh))
}
func (f *planFixture) install(_ context.Context, n plannedNode) error {
	return f.event("install" + n.reservation)
}
func (f *planFixture) bootstrap(context.Context) error { return f.event("bootstrap") }

func TestClusterPlan(t *testing.T) {
	cfg := production(t)
	monthly, setup := uint32(3999), uint32(0)
	cfg.NodePools[0].OrderApproval.MaxMonthlyCents = &monthly
	cfg.NodePools[0].OrderApproval.MaxSetupCents = &setup
	const reviews = "review1 review2 review3"
	const start = reviews + " approve3 preparetrue install1 bootstrap"
	for _, tc := range []struct {
		name     string
		existing int
		fail     string
		want     string
	}{
		{"fresh", 0, "", start + " check1 install2 check2 install3 check3"},
		{"plan", 0, "", reviews},
		{"failed review", 0, "review3", reviews},
		{"duplicate IPAM", 0, "collision", reviews},
		{"over price cap", 0, "price", reviews},
		{"over fee cap", 0, "fee", reviews},
		{"changed IP", 0, "address", reviews},
		{"approval denied", 0, "approve3", reviews + " approve3"},
		{"bootstrap lost", 0, "bootstrap", start},
		{"unready", 0, "check1", start + " check1"},
		{"order lost", 0, "install2", start + " check1 install2"},
		{"resume", 1, "", "check1 review2 review3 approve2 preparefalse install2 check2 install3 check3"},
		{"resume last", 2, "", "check2 review3 approve1 preparefalse install3 check3"},
		{"no changes", 3, "", "check3"},
		{"unverified existing", 2, "check2", "check2"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := planFixture{fail: tc.fail}
			var out bytes.Buffer
			err := runProductionPlan(t.Context(), cfg, tc.existing, &f, tc.name == "plan", &out, func(prompt string) error {
				if prompt != fmt.Sprintf("order %d for production", 3-tc.existing) {
					t.Fatal(prompt)
				}
				if tc.existing == 0 && !strings.Contains(out.String(), "EUR 119.97/month + EUR 0.00 setup") {
					t.Fatal("approval without total")
				}
				return f.event(fmt.Sprintf("approve%d", 3-tc.existing))
			})
			if (err == nil) != (tc.fail == "") || strings.Join(f.events, " ") != tc.want {
				t.Fatalf("events: %v, error: %v", f.events, err)
			}
		})
	}
}

func TestClusterConfirmationRequiresTerminalAndExactPhrase(t *testing.T) {
	const phrase = "order 3 for production"
	for _, line := range []string{"", "yes\n", "order 2 for production\n", phrase, phrase + "\n"} {
		for _, terminal := range []bool{true, false} {
			err := confirmCluster(strings.NewReader(line), io.Discard, terminal, phrase)
			if (err == nil) != (terminal && line == phrase+"\n") {
				t.Fatalf("line %q, terminal %t, error %v", line, terminal, err)
			}
		}
	}
}

func TestProductionPrefix(t *testing.T) {
	cfg := production(t)
	state := cluster.NodesState{}
	for i := range 3 {
		state.Nodes = append(state.Nodes, cluster.NodeState{Name: fmt.Sprintf("production-control-plane-%02d", i+1), PrivateIP: fmt.Sprintf("10.77.0.%d", 11+i), ServerID: fmt.Sprint(i), Pool: "control-plane", Role: "control-plane", Status: cluster.NodeStatusReady})
		if count, err := existingCount(cfg, &state); err != nil || count != i+1 {
			t.Fatalf("prefix %d: %v", count, err)
		}
	}
	first, second := state.Nodes[0], state.Nodes[1]
	badIP := second
	badIP.PrivateIP = first.PrivateIP
	partial := second
	partial.Status = cluster.NodeStatusProvisioning
	for _, nodes := range [][]cluster.NodeState{{second}, {first, first}, {first, badIP}, {first, partial}} {
		if _, err := existingCount(cfg, &cluster.NodesState{Nodes: nodes}); err == nil {
			t.Fatalf("accepted incomplete prefix %v", nodes)
		}
	}
}

func TestExactKubernetesMembershipAndAgents(t *testing.T) {
	want := memberAddresses(production(t), 3)
	var nodes []core.Node
	var agents []core.Pod
	for name, ip := range want {
		nodes = append(nodes, core.Node{
			ObjectMeta: metav1.ObjectMeta{Name: name, Labels: map[string]string{"node-role.kubernetes.io/control-plane": ""}},
			Status:     core.NodeStatus{Addresses: []core.NodeAddress{{Type: core.NodeInternalIP, Address: ip}}, Conditions: []core.NodeCondition{{Type: core.NodeReady, Status: core.ConditionTrue}}},
		})
		agents = append(agents, core.Pod{Spec: core.PodSpec{NodeName: name}, Status: core.PodStatus{Phase: core.PodRunning, Conditions: []core.PodCondition{{Type: core.PodReady, Status: core.ConditionTrue}}}})
	}
	if err := verifyControlPlanes(want, nodes); err != nil {
		t.Fatal(err)
	}
	if err := verifyCiliumAgents(want, agents); err != nil {
		t.Fatal(err)
	}
	agents[2].Status.Conditions[0].Status = core.ConditionFalse
	if verifyCiliumAgents(want, agents) == nil || verifyControlPlanes(want, nodes[:2]) == nil {
		t.Fatal("missing Ready member or Cilium agent")
	}
	for _, breakNode := range []func(*core.Node){
		func(n *core.Node) { n.Status.Addresses[0].Address = "10.77.0.99" },
		func(n *core.Node) { n.Status.Conditions[0].Status = core.ConditionUnknown },
		func(n *core.Node) { n.Labels = nil },
		func(n *core.Node) { n.Spec.Unschedulable = true },
		func(n *core.Node) { n.Name = nodes[0].Name },
	} {
		broken := nodes[2].DeepCopy()
		breakNode(broken)
		if verifyControlPlanes(want, []core.Node{nodes[0], nodes[1], *broken}) == nil {
			t.Fatal("accepted wrong or unready member")
		}
	}
}
