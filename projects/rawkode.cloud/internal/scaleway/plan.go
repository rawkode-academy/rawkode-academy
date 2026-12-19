package scaleway

import (
	"context"
	"errors"
	"fmt"
	"net/netip"
	"os"
	"path/filepath"
	"reflect"

	"github.com/gofrs/flock"
	vpc "github.com/scaleway/scaleway-sdk-go/api/vpc/v2"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

// OrderReview is process-local and contains no credentials or cloud-init.
type OrderReview struct {
	record                 orderRecord
	osID, osDisk, dataDisk string
}

func (r *OrderReview) equal(other *OrderReview) bool { return reflect.DeepEqual(r, other) }
func (r *OrderReview) Cost() (monthly, setup int64) {
	return r.record.Quote.MonthlyNanoEUR, r.record.Quote.SetupNanoEUR
}
func (r *OrderReview) Reservation() string { return r.record.ReservationID }

// LockAuthority protects provisioning, including preparatory PKI writes,
// across the whole interactive plan. Never create a new authority here.
// Provider POSTs still require a separate durable, exclusive intent.
func LockAuthority(project string) (func() error, error) {
	dir, err := orderDir(project)
	if err != nil {
		return nil, err
	}
	lock := flock.New(filepath.Join(dir, "authority"), flock.SetFlag(os.O_RDONLY))
	ok, err := lock.TryLock()
	if err != nil {
		return nil, fmt.Errorf("lock production order authority: %w", err)
	}
	if !ok {
		return nil, fmt.Errorf("order authority is busy, another provisioning command is running")
	}
	return lock.Unlock, nil
}

func CheckAuthority(project string) error {
	dir, err := orderDir(project)
	if err != nil {
		return err
	}
	if _, err := os.Lstat(filepath.Join(dir, pending)); !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("unresolved pending.json in %s: reconcile order with Scaleway, never retry or reset", dir)
	}
	return nil
}

// Require the existing, separately isolated private network. Never create
// a substitute network or modify routes during a cluster preflight.
func ReviewNetwork(ctx context.Context, c *Client, zone scw.Zone, project, vpcName, networkName string, addresses []string) (string, error) {
	region, err := zone.Region()
	if err != nil {
		return "", err
	}
	vpcs, err := c.VPC.ListVPCs(&vpc.ListVPCsRequest{Region: region, ProjectID: &project, Name: &vpcName}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return "", err
	}
	var vpcID string
	for _, v := range vpcs.Vpcs {
		if v == nil || v.Name != vpcName {
			continue
		}
		if vpcID != "" || !validID(v.ID) || v.ProjectID != project || !v.RoutingEnabled {
			return "", fmt.Errorf("ambiguous, foreign or unrouted VPC %s", vpcName)
		}
		vpcID = v.ID
	}
	if vpcID == "" {
		return "", fmt.Errorf("missing VPC %s", vpcName)
	}
	nets, err := c.VPC.ListPrivateNetworks(&vpc.ListPrivateNetworksRequest{Region: region, ProjectID: &project, Name: &networkName}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return "", err
	}
	var networkID string
	for _, n := range nets.PrivateNetworks {
		if n == nil || n.Name != networkName {
			continue
		}
		if networkID != "" || n.VpcID != vpcID || !validID(n.ID) || n.ProjectID != project || !n.DHCPEnabled {
			return "", fmt.Errorf("require one DHCP network %s in VPC %s", networkName, vpcName)
		}
		networkID = n.ID
	}
	if networkID == "" || len(addresses) == 0 {
		return "", fmt.Errorf("missing private network %s or reservations", networkName)
	}
	cidr, err := ResolvePrivateNetworkIPv4CIDR(ctx, c, region, networkID, addresses[0])
	if err != nil {
		return "", err
	}
	subnet, err := netip.ParsePrefix(cidr)
	if err != nil || subnet.Overlaps(netip.MustParsePrefix("10.244.0.0/16")) || subnet.Overlaps(netip.MustParsePrefix("10.96.0.0/12")) {
		return "", fmt.Errorf("invalid or overlapping private subnet")
	}
	for _, ip := range addresses {
		addr, err := netip.ParseAddr(ip)
		if err != nil || !subnet.Contains(addr) {
			return "", fmt.Errorf("reservation %s outside %s", ip, cidr)
		}
	}
	return networkID, nil
}

// Match every live server to its durable receipt and current private route.
// A provider-only server, stale receipt or moved reservation blocks the plan.
func VerifyFleet(ctx context.Context, c *Client, zone scw.Zone, project, networkName, networkID, offerID string, expected map[string]string) error {
	dir, err := orderDir(project)
	if err != nil {
		return err
	}
	records, err := readFleet(ctx, c, dir, project, zone)
	if err != nil {
		return err
	}
	if len(records) != len(expected) {
		return fmt.Errorf("unexpected Scaleway inventory size: got %d, expected %d", len(records), len(expected))
	}
	if len(expected) == 0 {
		return nil
	}
	links, err := ManagementLinks(ctx, c, zone, project, networkName)
	if err != nil {
		return err
	}
	for name, address := range expected {
		r, ok := records[name]
		link := links[r.ServerID]
		if !ok || r.NetworkID != networkID || r.PrivateIP != address || r.Approval.OfferID != offerID || link.IP != address || link.ReservationID != r.ReservationID || link.VLAN == 0 {
			return fmt.Errorf("receipt, hardware or private attachment mismatch for %s", name)
		}
	}
	return nil
}
