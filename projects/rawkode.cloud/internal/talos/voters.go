package talos

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"time"

	machine "github.com/siderolabs/talos/pkg/machinery/api/machine"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/emptypb"
)

// BootstrapNew is only for the just-configured first member. Wait with
// authenticated reads before the RPC. Talos v1.13.14 returns these two
// precondition failures before calling EtcdBootstrapper. A lost response,
// existing data or any other error is ambiguous and must never be retried.
func (c *Client) BootstrapNew(ctx context.Context) error {
	if c.insecure || c.machine == nil {
		return fmt.Errorf("bootstrap requires authenticated Talos")
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Minute)
	defer cancel()
	if err := c.HealthCheck(ctx); err != nil {
		return err
	}
	for {
		err := c.Bootstrap(ctx)
		if err == nil {
			return nil
		}
		var rpc interface{ GRPCStatus() *status.Status }
		if !errors.As(err, &rpc) || !safeBootstrapRefusal(rpc.GRPCStatus()) {
			return fmt.Errorf("bootstrap stopped, inspect authenticated etcd state before recovery: %w", err)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(10 * time.Second):
		}
	}
}

func safeBootstrapRefusal(s *status.Status) bool {
	return s.Code() == codes.FailedPrecondition && (s.Message() == "bootstrap is not available yet" || s.Message() == "time is not in sync yet")
}

// CheckVoters asks each authenticated member for its own status and local
// membership. All members must see the same elected leader and voter IDs.
func CheckVoters(ctx context.Context, config []byte, expected map[string]string) error {
	if len(expected) == 0 {
		return fmt.Errorf("no expected voters")
	}
	var leader uint64
	var voters map[string]uint64
	for name, addr := range expected {
		c, err := NewClient(addr, config)
		if err != nil {
			return err
		}
		list, st, err := c.localEtcd(ctx)
		c.Close()
		if err != nil {
			return fmt.Errorf("etcd on %s: %w", name, err)
		}
		ids, err := verifyVoters(name, expected, list, st)
		if err != nil {
			return err
		}
		if leader != 0 && leader != st.Leader {
			return fmt.Errorf("etcd voters disagree on leader")
		}
		for host, id := range voters {
			if ids[host] != id {
				return fmt.Errorf("etcd membership differs for %s", host)
			}
		}
		leader, voters = st.Leader, ids
	}
	return nil
}

func (c *Client) localEtcd(ctx context.Context) ([]*machine.EtcdMember, *machine.EtcdMemberStatus, error) {
	list, err := c.machine.EtcdMemberList(ctx, &machine.EtcdMemberListRequest{QueryLocal: true})
	if err != nil {
		return nil, nil, err
	}
	st, err := c.machine.EtcdStatus(ctx, &emptypb.Empty{})
	if err != nil {
		return nil, nil, err
	}
	if len(list.GetMessages()) != 1 || len(st.GetMessages()) != 1 || list.Messages[0].GetMetadata().GetError() != "" || st.Messages[0].GetMetadata().GetError() != "" {
		return nil, nil, fmt.Errorf("unexpected local etcd response")
	}
	return list.Messages[0].GetMembers(), st.Messages[0].GetMemberStatus(), nil
}

func verifyVoters(name string, want map[string]string, list []*machine.EtcdMember, st *machine.EtcdMemberStatus) (map[string]uint64, error) {
	if len(list) != len(want) || st == nil || st.MemberId == 0 || st.Leader == 0 || st.IsLearner || len(st.Errors) != 0 {
		return nil, fmt.Errorf("%s: expected %d healthy etcd voters, got %d members", name, len(want), len(list))
	}
	ids := map[string]uint64{}
	seen := map[uint64]bool{}
	for _, m := range list {
		addr, ok := want[m.GetHostname()]
		if !ok || m == nil || m.IsLearner || m.Id == 0 || seen[m.Id] || ids[m.Hostname] != 0 ||
			!slices.Equal(m.PeerUrls, []string{"https://" + addr + ":2380"}) {
			return nil, fmt.Errorf("%s: unexpected etcd member identity, peer address or learner", name)
		}
		ids[m.Hostname] = m.Id
		seen[m.Id] = true
	}
	if !seen[st.Leader] || ids[name] != st.MemberId {
		return nil, fmt.Errorf("%s: local voter or leader ID mismatch", name)
	}
	return ids, nil
}
