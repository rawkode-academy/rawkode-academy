package talos

import (
	"context"
	"testing"

	machine "github.com/siderolabs/talos/pkg/machinery/api/machine"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/emptypb"
)

type bootstrapMachine struct {
	machine.MachineServiceClient
	attempts int
	err      error
}

func (m *bootstrapMachine) ServiceList(context.Context, *emptypb.Empty, ...grpc.CallOption) (*machine.ServiceListResponse, error) {
	return &machine.ServiceListResponse{}, nil
}
func (m *bootstrapMachine) Bootstrap(context.Context, *machine.BootstrapRequest, ...grpc.CallOption) (*machine.BootstrapResponse, error) {
	m.attempts++
	return &machine.BootstrapResponse{}, m.err
}

func TestBootstrapNewStopsAfterAmbiguousResult(t *testing.T) {
	for _, code := range []codes.Code{codes.OK, codes.Unavailable, codes.DeadlineExceeded, codes.FailedPrecondition, codes.AlreadyExists} {
		peer := &bootstrapMachine{err: status.Error(code, "lost response or existing data")}
		c := Client{machine: peer}
		if err := c.BootstrapNew(t.Context()); peer.attempts != 1 || (err == nil) != (code == codes.OK) {
			t.Fatalf("%v: bootstrap attempted %d times, got %v", code, peer.attempts, err)
		}
	}
	for _, message := range []string{"time is not in sync yet", "bootstrap is not available yet"} {
		if !safeBootstrapRefusal(status.New(codes.FailedPrecondition, message)) || safeBootstrapRefusal(status.New(codes.Unavailable, message)) {
			t.Fatal(message)
		}
	}
}

func TestVoters(t *testing.T) {
	want := map[string]string{"one": "10.77.0.11", "two": "10.77.0.12"}
	for _, cause := range []string{"", "leader", "local", "learner", "alarm", "duplicate", "foreign", "peer", "missing"} {
		voters := []*machine.EtcdMember{
			{Id: 1, Hostname: "one", PeerUrls: []string{"https://10.77.0.11:2380"}},
			{Id: 2, Hostname: "two", PeerUrls: []string{"https://10.77.0.12:2380"}},
		}
		st := &machine.EtcdMemberStatus{MemberId: 1, Leader: 2}
		switch cause {
		case "leader":
			st.Leader = 3
		case "local":
			st.MemberId = 2
		case "learner":
			voters[1].IsLearner = true
		case "alarm":
			st.Errors = []string{"alarm"}
		case "duplicate":
			voters[1].Id = 1
		case "foreign":
			voters[1].Hostname = "three"
		case "peer":
			voters[1].PeerUrls = []string{"https://10.77.0.13:2380"}
		case "missing":
			voters = voters[:1]
		}
		if _, err := verifyVoters("one", want, voters, st); (err == nil) != (cause == "") {
			t.Fatalf("%q: %v", cause, err)
		}
	}
}
