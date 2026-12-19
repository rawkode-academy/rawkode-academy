package scaleway

import (
	"context"
	"fmt"
	"log/slog"
	"net"
	"strings"
	"time"

	baremetal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v1"
	baremetalv3 "github.com/scaleway/scaleway-sdk-go/api/baremetal/v3"
	iam "github.com/scaleway/scaleway-sdk-go/api/iam/v1alpha1"
	ipam "github.com/scaleway/scaleway-sdk-go/api/ipam/v1"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

var privateNetworkIPIDLookup = findPrivateNetworkIPIDByAddress
var addServerPrivateNetworkWithIPAMIDs = func(ctx context.Context, client *Client, req *baremetalv3.PrivateNetworkAPIAddServerPrivateNetworkRequest) (*baremetalv3.ServerPrivateNetwork, error) {
	return baremetalv3.NewPrivateNetworkAPI(client.Core).AddServerPrivateNetwork(req, scw.WithContext(ctx))
}

// ProvisionParams holds all parameters for creating a server with OS install.
type ProvisionParams struct {
	Reviewed                 *OrderReview
	PrivateBootstrap         func(context.Context, string) (string, error)
	OfferName                string
	Approval                 OrderApproval
	Zone                     scw.Zone
	OSID                     string
	Name                     string
	PrivateNetworkID         string
	BillingCycle             string
	PivotOSDisk              string
	PivotDataDisk            string
	PrivateNetworkReservedIP string
}

// OrderServer creates a new bare metal server with Scaleway and triggers OS
// installation with a Talos pivot cloud-init script.
func OrderServer(ctx context.Context, client *Client, params ProvisionParams) (*baremetal.Server, error) {
	review, partitioningSchema, err := inspectOrder(ctx, client, params)
	if err != nil {
		return nil, err
	}
	if params.Reviewed != nil && !params.Reviewed.equal(review) {
		return nil, fmt.Errorf("order details or quote changed since approval for %s, review again", params.Name)
	}
	record := review.record
	a := record.Approval
	project := record.Project
	reservation := record.ReservationID
	dir, err := orderDir(project)
	if err != nil {
		return nil, err
	}
	if err := claimOrder(dir, &record); err != nil {
		return nil, err
	}
	// Leave pending in place on every error. No other call orders, attaches
	// or installs on this authority until the operator resolves the attempt.
	req := &baremetal.CreateServerRequest{Zone: params.Zone, ProjectID: &project, Name: record.Name, OfferID: a.OfferID,
		Tags: []string{"rawkode-cloud", record.Tag}, Description: "Provisioned by rkc",
		CommitmentPeriod: baremetal.CommitmentPeriodOneMonth, OptionIDs: []string{}}
	if a.OptionMode == "paid" {
		req.OptionIDs = []string{a.PrivateNetworkOptionID}
	}
	server, err := client.Baremetal.CreateServer(req, scw.WithContext(ctx))
	if err != nil || server == nil || !validID(server.ID) {
		return nil, fmt.Errorf("unknown order outcome for %s (%s): reconcile pending.json and provider inventory, do not retry", record.Name, record.Tag)
	}
	record.ServerID = server.ID
	if err := persist(dir, receipt(record.Name), record); err != nil {
		return nil, fmt.Errorf("ordered %s but failed to record UUID: reconcile manually: %w", server.ID, err)
	}
	if !record.matches(server) {
		return nil, fmt.Errorf("ordered %s with unexpected identity: reconcile manually", server.ID)
	}
	slog.Info("order recorded", "name", record.Name, "server_id", server.ID)
	ready, err := WaitForReady(ctx, client, server.ID, params.Zone)
	if err != nil {
		return nil, fmt.Errorf("ordered %s, wait for delivery: %w", server.ID, err)
	}
	if !record.matches(ready) || ready.Install != nil || ready.Commitment == nil || ready.Commitment.Period != req.CommitmentPeriod {
		return nil, fmt.Errorf("identity, commitment or install state changed for %s: reconcile manually", server.ID)
	}
	if err := addServerPrivateNetworkWithReservedIP(ctx, client, params.Zone, server.ID, params.PrivateNetworkID, params.PrivateNetworkReservedIP, reservation); err != nil {
		return nil, fmt.Errorf("attach ordered server %s: %w", server.ID, err)
	}
	script, err := params.PrivateBootstrap(ctx, server.ID)
	if err != nil {
		return nil, fmt.Errorf("ordered %s, prepare private boot: %w", server.ID, err)
	}
	data := []byte(script)
	updated, err := client.Baremetal.UpdateServer(&baremetal.UpdateServerRequest{ServerID: server.ID, Zone: params.Zone, UserData: &data}, scw.WithContext(ctx))
	if err != nil {
		return nil, fmt.Errorf("ordered %s, set cloud-init: %w", server.ID, err)
	}
	if !record.matches(updated) || updated.Install != nil {
		return nil, fmt.Errorf("unexpected server state before install for %s: reconcile manually", server.ID)
	}
	installed, err := client.Baremetal.InstallServer(&baremetal.InstallServerRequest{ServerID: server.ID, Zone: params.Zone, OsID: params.OSID,
		Hostname: "talos-pivot", SSHKeyIDs: []string{a.SSHKeyID}, PartitioningSchema: partitioningSchema}, scw.WithContext(ctx))
	if err != nil {
		return nil, fmt.Errorf("ordered %s, start installation: %w", server.ID, err)
	}
	if !record.matches(installed) {
		return nil, fmt.Errorf("ambiguous installation response for %s: reconcile manually", server.ID)
	}
	if err := finishOrder(dir); err != nil {
		return nil, fmt.Errorf("ordered %s: reconcile journal: %w", server.ID, err)
	}
	return server, nil
}

// ReviewOrder exercises all allocation prerequisites without claiming an
// intent or writing anything. OrderServer checks them again just before POST.
func ReviewOrder(ctx context.Context, client *Client, params ProvisionParams) (*OrderReview, error) {
	r, _, err := inspectOrder(ctx, client, params)
	return r, err
}

func inspectOrder(ctx context.Context, client *Client, params ProvisionParams) (*OrderReview, *baremetal.Schema, error) {
	a := params.Approval
	if err := a.Validate(params.BillingCycle); err != nil {
		return nil, nil, err
	}
	project, _ := client.Core.GetDefaultProjectID()
	if err := CheckOrderJournal(project, params.Name); err != nil {
		return nil, nil, err
	}
	dir, err := orderDir(project)
	if err != nil {
		return nil, nil, err
	}
	if params.PrivateBootstrap == nil || params.PrivateNetworkID == "" || params.PrivateNetworkReservedIP == "" || params.OfferName == "" {
		return nil, nil, fmt.Errorf("private bootstrap, approved reservation and offer name required")
	}
	region, err := params.Zone.Region()
	if err != nil {
		return nil, nil, err
	}
	key, err := client.IAM.GetSSHKey(&iam.GetSSHKeyRequest{SSHKeyID: a.SSHKeyID}, scw.WithContext(ctx))
	if err != nil || key.ID != a.SSHKeyID || key.Disabled || key.ProjectID != project {
		return nil, nil, fmt.Errorf("approved SSH key unavailable, disabled or outside order project")
	}
	osInfo, err := client.Baremetal.GetOS(&baremetal.GetOSRequest{Zone: params.Zone, OsID: params.OSID}, scw.WithContext(ctx))
	if err != nil || osInfo.ID != params.OSID || !osInfo.Enabled || !osInfo.CustomPartitioningSupported {
		return nil, nil, fmt.Errorf("approved OS unavailable or does not support custom partitioning")
	}
	partitioningSchema, err := buildInstallPartitioningSchema(params)
	if err != nil {
		return nil, nil, fmt.Errorf("build install partitioning schema: %w", err)
	}
	reservation, err := privateNetworkIPIDLookup(ctx, client.IPAM, region, params.PrivateNetworkID, params.PrivateNetworkReservedIP)
	if err != nil || !validID(reservation) {
		return nil, nil, fmt.Errorf("verify approved private reservation before ordering")
	}
	if err := checkFleet(ctx, client, dir, project, params.Zone); err != nil {
		return nil, nil, err
	}
	price, err := getQuote(ctx, client, params)
	if err != nil {
		return nil, nil, err
	}
	record := orderRecord{Project: project, Name: params.Name, Zone: params.Zone, OfferName: params.OfferName, Approval: a,
		NetworkID: params.PrivateNetworkID, ReservationID: reservation, PrivateIP: params.PrivateNetworkReservedIP, Quote: price}

	return &OrderReview{record: record, osID: params.OSID, osDisk: params.PivotOSDisk, dataDisk: params.PivotDataDisk}, partitioningSchema, nil
}

// WaitForReady polls Scaleway until the server reaches a terminal state.
func WaitForReady(ctx context.Context, client *Client, serverID string, zone scw.Zone) (*baremetal.Server, error) {
	ticker := time.NewTimer(0)
	defer ticker.Stop()

	timeout := time.After(45 * time.Minute)

	for {
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-timeout:
			return nil, fmt.Errorf("server %s did not become ready within 45 minutes", serverID)
		case <-ticker.C:
			ticker.Reset(30 * time.Second)
			server, err := client.Baremetal.GetServer(&baremetal.GetServerRequest{
				Zone:     zone,
				ServerID: serverID,
			})
			if err != nil {
				slog.Warn("poll failed, retrying", "error", err)
				continue
			}

			slog.Info("server status", "status", server.Status, "server_id", serverID)

			switch server.Status {
			case baremetal.ServerStatusReady:
				return server, nil
			case baremetal.ServerStatusError:
				return nil, fmt.Errorf("server entered error state: %s", serverID)
			case baremetal.ServerStatusLocked:
				return nil, fmt.Errorf("server is locked (billing issue?): %s", serverID)
			default:
				continue
			}
		}
	}
}

func buildInstallPartitioningSchema(params ProvisionParams) (*baremetal.Schema, error) {
	osDisk := strings.TrimSpace(params.PivotOSDisk)
	if osDisk == "" {
		return nil, fmt.Errorf("pivot_os_disk is required for custom partitioning")
	}

	dataDisk := strings.TrimSpace(params.PivotDataDisk)
	if dataDisk == osDisk {
		return nil, fmt.Errorf("pivot_data_disk must differ from pivot_os_disk")
	}

	const (
		uefiSizeBytes = 512 * 1024 * 1024
		swapSizeBytes = 4 * 1024 * 1024 * 1024
		bootSizeBytes = 512 * 1024 * 1024
		rootSizeBytes = 1018839433216
	)

	disks := []*baremetal.SchemaDisk{
		{
			Device: osDisk,
			Partitions: []*baremetal.SchemaPartition{
				{Label: baremetal.SchemaPartitionLabelUefi, Number: 1, Size: scw.Size(uefiSizeBytes)},
				{Label: baremetal.SchemaPartitionLabelSwap, Number: 2, Size: scw.Size(swapSizeBytes)},
				{Label: baremetal.SchemaPartitionLabelBoot, Number: 3, Size: scw.Size(bootSizeBytes)},
				{Label: baremetal.SchemaPartitionLabelRoot, Number: 4, Size: scw.Size(rootSizeBytes)},
			},
		},
	}

	filesystems := []*baremetal.SchemaFilesystem{
		{Device: partitionDeviceForInstall(osDisk, 1), Format: baremetal.SchemaFilesystemFormatFat32, Mountpoint: "/boot/efi"},
		{Device: partitionDeviceForInstall(osDisk, 3), Format: baremetal.SchemaFilesystemFormatExt4, Mountpoint: "/boot"},
		{Device: partitionDeviceForInstall(osDisk, 4), Format: baremetal.SchemaFilesystemFormatExt4, Mountpoint: "/"},
	}

	if dataDisk != "" {
		disks = append(disks, &baremetal.SchemaDisk{
			Device: dataDisk,
			Partitions: []*baremetal.SchemaPartition{
				{Label: baremetal.SchemaPartitionLabelData, Number: 1, Size: scw.Size(rootSizeBytes)},
			},
		})
	}

	return &baremetal.Schema{
		Disks:       disks,
		Filesystems: filesystems,
		Raids:       []*baremetal.SchemaRAID{},
		Zfs: &baremetal.SchemaZFS{
			Pools: []*baremetal.SchemaPool{},
		},
	}, nil
}

func partitionDeviceForInstall(disk string, number uint32) string {
	if strings.HasPrefix(disk, "/dev/nvme") || strings.HasPrefix(disk, "/dev/mmcblk") {
		return fmt.Sprintf("%sp%d", disk, number)
	}
	return fmt.Sprintf("%s%d", disk, number)
}

func addServerPrivateNetworkWithReservedIP(ctx context.Context, client *Client, zone scw.Zone, serverID, privateNetworkID, reservedIP, approvedID string) error {
	reservedIP = strings.TrimSpace(reservedIP)
	if reservedIP == "" {
		return fmt.Errorf("reserved private IP cannot be empty")
	}
	if parsed := net.ParseIP(reservedIP); parsed == nil || parsed.To4() == nil {
		return fmt.Errorf("reserved private IP must be a valid IPv4 address, got %q", reservedIP)
	}

	region, err := zone.Region()
	if err != nil {
		return fmt.Errorf("derive region from zone %q: %w", zone, err)
	}

	reservedIPID, err := privateNetworkIPIDLookup(ctx, client.IPAM, region, privateNetworkID, reservedIP)
	if err != nil {
		return err
	}

	if approvedID == "" || reservedIPID != approvedID {
		return fmt.Errorf("private reservation ID changed after order")
	}
	req := &baremetalv3.PrivateNetworkAPIAddServerPrivateNetworkRequest{
		Zone:             zone,
		ServerID:         serverID,
		PrivateNetworkID: privateNetworkID,
		IpamIPIDs:        []string{reservedIPID},
	}

	if _, err := addServerPrivateNetworkWithIPAMIDs(ctx, client, req); err != nil {
		return fmt.Errorf("attach reserved private IP %s via baremetal v3: %w", reservedIP, err)
	}

	return nil
}

func findPrivateNetworkIPIDByAddress(ctx context.Context, ipamAPI *ipam.API, region scw.Region, privateNetworkID, targetIPv4 string) (string, error) {
	resp, err := ipamAPI.ListIPs(&ipam.ListIPsRequest{
		Region:           region,
		PrivateNetworkID: &privateNetworkID,
	}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return "", fmt.Errorf("list ipam ips for private network %s: %w", privateNetworkID, err)
	}

	var matched string
	for _, candidate := range resp.IPs {
		if candidate == nil || candidate.Address.IP == nil || candidate.Address.IP.To4() == nil {
			continue
		}
		if candidate.Address.IP.String() != targetIPv4 {
			continue
		}
		if candidate.Resource != nil && candidate.Resource.ID != "" {
			return "", fmt.Errorf("reserved ip %s (%s) is already attached to resource %s (%s)", targetIPv4, candidate.ID, candidate.Resource.ID, candidate.Resource.Type)
		}
		if matched != "" || candidate.ID == "" {
			return "", fmt.Errorf("ambiguous private reservation %s", targetIPv4)
		}
		matched = candidate.ID
	}
	if matched != "" {
		return matched, nil
	}
	return "", fmt.Errorf("reserved ip %s was not found in private network %s", targetIPv4, privateNetworkID)
}
