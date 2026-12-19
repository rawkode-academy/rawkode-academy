package scaleway

import (
	"testing"

	metal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v3"
	ipam "github.com/scaleway/scaleway-sdk-go/api/ipam/v1"
)

func TestManagementAttachment(t *testing.T) {
	vlan := uint32(1024)
	a := &metal.ServerPrivateNetwork{Status: metal.ServerPrivateNetworkStatusAttached, PrivateNetworkID: "private", ServerID: "server", Vlan: &vlan, IpamIPIDs: []string{"v6", "v4"}}
	ips := []*ipam.IP{
		{ID: "v4", Address: mustIPNet(t, "10.1.2.3/32")},
		{ID: "v6", Address: mustIPNet(t, "fdab::2/128")},
		{ID: "other", Address: mustIPNet(t, "10.2.3.4/32")},
	}
	lookup := func() (map[string]ManagementLink, error) {
		return mapManagementLinks("private", []*metal.ServerPrivateNetwork{a}, ips)
	}
	got, err := lookup()
	if err != nil || got["server"] != (ManagementLink{IP: "10.1.2.3", ReservationID: "v4", VLAN: vlan}) {
		t.Fatal(got, err)
	}
	a.IpamIPIDs = append(a.IpamIPIDs, "other")
	if _, err := lookup(); err == nil {
		t.Fatal("ambiguous IP accepted")
	}
	a.PrivateNetworkID = "wrong"
	if got, err := lookup(); err != nil || len(got) != 0 {
		t.Fatal(got, err)
	}
}
