package scaleway

import (
	"context"
	"fmt"
	"net/netip"

	metal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v3"
	ipam "github.com/scaleway/scaleway-sdk-go/api/ipam/v1"
	vpc "github.com/scaleway/scaleway-sdk-go/api/vpc/v2"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

type ManagementLink struct {
	IP            string
	ReservationID string
	VLAN          uint32
}

// ManagementLinks is read-only. Bare Metal's public address list is not a
// reliable inventory of Private Network attachments. Match the server UUID.
func ManagementLinks(ctx context.Context, client *Client, zone scw.Zone, project, name string) (map[string]ManagementLink, error) {
	region, err := zone.Region()
	if err != nil {
		return nil, err
	}
	networks, err := client.VPC.ListPrivateNetworks(&vpc.ListPrivateNetworksRequest{Region: region, ProjectID: &project, Name: &name}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return nil, err
	}
	var id string
	for _, n := range networks.PrivateNetworks {
		if n == nil || n.Name != name {
			continue
		}
		if id != "" {
			return nil, fmt.Errorf("ambiguous private network %q", name)
		}
		id = n.ID
	}
	if id == "" {
		return nil, fmt.Errorf("private network %q missing", name)
	}
	ips, err := listPrivateNetworkIPAMIPs(ctx, client, region, id)
	if err != nil {
		return nil, err
	}
	attachments, err := client.BaremetalPrivateNetworkV3.ListServerPrivateNetworks(&metal.PrivateNetworkAPIListServerPrivateNetworksRequest{Zone: zone, PrivateNetworkID: &id, ProjectID: &project}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return nil, err
	}
	return mapManagementLinks(id, attachments.ServerPrivateNetworks, ips)
}

// Use the attachment's IPAM IDs instead of assuming the IP resource ID is
// the server UUID. Never infer the VLAN from the network or pool name.
func mapManagementLinks(network string, attachments []*metal.ServerPrivateNetwork, ips []*ipam.IP) (map[string]ManagementLink, error) {
	byID := map[string]string{}
	for _, ip := range ips {
		if ip == nil || ip.ID == "" {
			continue
		}
		prefix, err := netip.ParsePrefix(ip.Address.String())
		if err == nil && prefix.Addr().Is4() && prefix.Addr().IsPrivate() {
			byID[ip.ID] = prefix.Addr().String()
		}
	}
	out := map[string]ManagementLink{}
	for _, a := range attachments {
		if a == nil || a.PrivateNetworkID != network || a.ServerID == "" || a.Status != metal.ServerPrivateNetworkStatusAttached || a.Vlan == nil || *a.Vlan < 1 || *a.Vlan > 4094 {
			continue
		}
		for _, id := range a.IpamIPIDs {
			if ip := byID[id]; ip != "" {
				if _, seen := out[a.ServerID]; seen {
					return nil, fmt.Errorf("ambiguous IPv4 attachment for %s", a.ServerID)
				}
				out[a.ServerID] = ManagementLink{IP: ip, VLAN: *a.Vlan, ReservationID: id}
			}
		}
	}
	return out, nil
}
