package cmd

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/rawkode-academy/rawkode-cloud3/internal/config"
	"github.com/rawkode-academy/rawkode-cloud3/internal/infisical"
	"github.com/rawkode-academy/rawkode-cloud3/internal/operation"
	"github.com/rawkode-academy/rawkode-cloud3/internal/scaleway"
	"github.com/rawkode-academy/rawkode-cloud3/internal/talos"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

type productionCluster struct {
	cfg                        *config.Config
	provider                   *scaleway.Client
	secrets                    *infisical.Client
	network, networkName, osID string
	zone                       scw.Zone
	initialCount               int
	first                      *operation.Operation
	assets                     *talos.GenConfigResult
}

func inspectProduction(ctx context.Context, cfg *config.Config) (*productionCluster, int, error) {
	inf, err := getOrCreateInfisicalClient(ctx, cfg)
	if err != nil {
		return nil, 0, err
	}
	if err := cfg.LoadRuntimeSecretsWithClient(ctx, inf); err != nil {
		return nil, 0, err
	}
	project, err := inf.GetProject(ctx, cfg.Infisical.ProjectID)
	if err != nil {
		return nil, 0, fmt.Errorf("verify Infisical project: %w", err)
	}
	if project == nil || project.ID != cfg.Infisical.ProjectID || project.Slug != cfg.Infisical.ProjectSlug || project.OrgID == "" {
		return nil, 0, fmt.Errorf("unexpected Infisical project")
	}
	key, secret := cfg.ScalewayCredentials()
	c, err := scaleway.NewClient(key, secret, cfg.Scaleway.ProjectID, cfg.Scaleway.OrganizationID)
	if err != nil {
		return nil, 0, err
	}
	p := cfg.NodePools[0]
	zone := scw.Zone(p.Zone)
	networkName, err := cfg.ScalewayPrivateNetworkName()
	if err != nil {
		return nil, 0, err
	}
	network, err := scaleway.ReviewNetwork(ctx, c, zone, cfg.Scaleway.ProjectID, cfg.Environment, networkName, p.ReservedPrivateIPs)
	if err != nil {
		return nil, 0, err
	}
	a := &productionCluster{cfg: cfg, provider: c, secrets: inf, network: network, networkName: networkName, zone: zone}
	count, err := a.inventory(ctx)
	if err != nil {
		return nil, 0, err
	}
	a.initialCount = count
	if count != 0 {
		// Never call create-or-generate helpers on an existing fleet. Reuse
		// only the persisted Talos identity used to verify the live cluster.
		assets, err := inf.GetSecrets(ctx, cfg.Infisical.ProjectID, cfg.Infisical.Environment, infisicalSecretPathForCluster(cfg))
		if err != nil {
			return nil, 0, err
		}
		for _, key := range []string{infisicalTalosConfigKey, infisicalTalosControlPlaneKey, infisicalTalosSecretsKey} {
			if strings.TrimSpace(assets[key]) == "" {
				return nil, 0, fmt.Errorf("missing %s for existing servers: restore verified Talos credentials", key)
			}
		}
		a.assets = &talos.GenConfigResult{Talosconfig: []byte(assets[infisicalTalosConfigKey]), ControlPlane: []byte(assets[infisicalTalosControlPlaneKey])}
	}
	if count < p.Size {
		a.osID, err = scaleway.ResolveUbuntuOSID(ctx, c, zone, p.OrderApproval.OfferID)
		if err != nil {
			return nil, 0, err
		}
	}
	return a, count, nil
}

func (a *productionCluster) inventory(ctx context.Context) (int, error) {
	state, err := loadNodeState(ctx, a.cfg)
	if err != nil {
		return 0, err
	}
	count, err := existingCount(a.cfg, state)
	if err != nil {
		return 0, err
	}
	err = scaleway.VerifyFleet(ctx, a.provider, a.zone, a.cfg.Scaleway.ProjectID, a.networkName, a.network, a.cfg.NodePools[0].OrderApproval.OfferID, memberAddresses(a.cfg, count))
	return count, err
}

func (a *productionCluster) review(ctx context.Context, i int) (plannedNode, error) {
	p := &a.cfg.NodePools[0]
	ip := p.ReservedPrivateIPs[i]
	params := scaleway.ProvisionParams{
		PrivateBootstrap: privateBootstrap(a.cfg, p, a.provider, a.zone, ip),
		OfferName:        p.Offer, Approval: p.OrderApproval, Zone: a.zone, OSID: a.osID,
		Name: pooledNodeName(a.cfg.Environment, p.Name, i+1), PrivateNetworkID: a.network,
		PrivateNetworkReservedIP: ip, BillingCycle: p.BillingCycle, PivotOSDisk: p.Disks.OS, PivotDataDisk: p.Disks.Data,
	}
	r, err := scaleway.ReviewOrder(ctx, a.provider, params)
	if err != nil {
		return plannedNode{}, err
	}
	params.Reviewed = r
	monthly, setup := r.Cost()
	return plannedNode{params: params, monthly: monthly, setup: setup, reservation: r.Reservation()}, nil
}

func (a *productionCluster) prepare(ctx context.Context, fresh bool) error {
	p := a.cfg.NodePools[0]
	count, err := a.inventory(ctx)
	if err != nil {
		return err
	}
	if count != a.initialCount {
		return fmt.Errorf("inventory changed during approval, review again")
	}
	if fresh {
		if err := prepareInstaller(ctx, a.cfg); err != nil {
			return err
		}
		assets, err := ensureTalosAssets(ctx, a.cfg, p.ReservedPrivateIPs[0], a.secrets)
		if err != nil {
			return err
		}
		a.assets = assets
	}
	// Check the shared machine template for every slot before the first
	// allocation. The actual tagged VLAN is discovered after attachment.
	for i, ip := range p.ReservedPrivateIPs {
		name := pooledNodeName(a.cfg.Environment, p.Name, i+1)
		if _, err := renderNodeTalosConfig(a.cfg, a.assets.ControlPlane, name, p.Type, ip, 1); err != nil {
			return fmt.Errorf("validate machine template for %s: %w", name, err)
		}
	}
	return nil
}

func (a *productionCluster) install(ctx context.Context, n plannedNode) error {
	p := n.params
	if p.Reviewed == nil {
		return fmt.Errorf("missing reviewed order")
	}
	server, err := scaleway.OrderServer(ctx, a.provider, p)
	if err != nil {
		return err
	}
	op := operation.New(operation.GenerateID(), operation.TypeAddNode, a.cfg.Environment, nil)
	for key, value := range map[string]string{"nodeName": p.Name, "serverId": server.ID, "poolName": a.cfg.NodePools[0].Name, "privateIP": p.PrivateNetworkReservedIP, "privateNetworkID": a.network, "zone": string(a.zone), "controlPlaneEndpoint": a.cfg.NodePools[0].ReservedPrivateIPs[0]} {
		op.SetContext(key, value)
	}
	if err := phaseWaitServer(ctx, op, a.cfg); err != nil {
		return err
	}
	ip := p.PrivateNetworkReservedIP
	if err := talos.WaitForMaintenance(ctx, ip, 30*time.Minute); err != nil {
		return err
	}
	vlan, _ := op.Context["vlan"].(uint32)
	rendered, err := renderNodeTalosConfig(a.cfg, a.assets.ControlPlane, p.Name, config.NodeTypeControlPlane, ip, vlan)
	if err != nil {
		return err
	}
	client, err := maintenanceClient(p.Name, server.ID, ip)
	if err != nil {
		return err
	}
	defer client.Close()
	apply, cancel := context.WithTimeout(ctx, 5*time.Minute)
	defer cancel()
	if err := client.ApplyConfig(apply, rendered); err != nil {
		return err
	}
	if ip == a.cfg.NodePools[0].ReservedPrivateIPs[0] {
		a.first = op
	}
	return nil
}

func (a *productionCluster) bootstrap(ctx context.Context) error {
	if a.first == nil {
		return fmt.Errorf("bootstrap requires a newly installed first control plane")
	}
	op := a.first
	a.first = nil
	client, err := talos.NewClient(op.GetContextString("privateIP"), a.assets.Talosconfig)
	if err != nil {
		return err
	}
	defer client.Close()
	if err := client.BootstrapNew(ctx); err != nil {
		return err
	}
	if err := phasePostBootstrap(ctx, op, a.cfg); err != nil {
		return err
	}
	return phaseBootstrapSecrets(ctx, op, a.cfg)
}
