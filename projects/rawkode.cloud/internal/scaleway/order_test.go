package scaleway

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	baremetal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v1"
	iam "github.com/scaleway/scaleway-sdk-go/api/iam/v1alpha1"
	ipam "github.com/scaleway/scaleway-sdk-go/api/ipam/v1"
	vpc "github.com/scaleway/scaleway-sdk-go/api/vpc/v2"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

const (
	projectID     = "00000000-0000-0000-0000-000000000001"
	offerID       = "00000000-0000-0000-0000-000000000002"
	optionID      = "00000000-0000-0000-0000-000000000003"
	keyID         = "00000000-0000-0000-0000-000000000004"
	serverID      = "00000000-0000-0000-0000-000000000005"
	reservationID = "00000000-0000-0000-0000-000000000006"
	node          = "production-control-plane-01"
)

type orderFixture struct {
	client                     *Client
	params                     ProvisionParams
	dir                        string
	offer, key, option         map[string]any
	scenario                   string
	orders, attaches, installs atomic.Int32
}

func money(units int) map[string]any {
	return map[string]any{"currency_code": "EUR", "units": units, "nanos": 0}
}

// Exercise the real SDK, including request serialization, one-shot HTTP
// transport, IAM key lookup, inventory, IPAM and the v3 attachment endpoint.
func orderFixtureFor(t *testing.T, scenario string) *orderFixture {
	t.Helper()
	home := t.TempDir()
	t.Setenv("HOME", home)
	dir := filepath.Join(home, ".local", "state", "rawkode-cloud")
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "authority"), []byte(projectID), 0600); err != nil {
		t.Fatal(err)
	}
	monthly, setup := uint32(10500), uint32(2500)
	f := &orderFixture{
		dir: dir, scenario: scenario,
		params: ProvisionParams{Zone: scw.ZoneFrPar1, Name: node, OfferName: "EM-A610R-NVMe", BillingCycle: "monthly",
			PrivateNetworkID: "network", PrivateNetworkReservedIP: "10.77.0.11", OSID: "ubuntu", PivotOSDisk: "/dev/nvme0n1",
			PrivateBootstrap: func(context.Context, string) (string, error) { return "fixture", nil },
			Approval:         OrderApproval{OfferID: offerID, PrivateNetworkOptionID: optionID, OptionMode: "paid", Commitment: "one_month", MaxMonthlyCents: &monthly, MaxSetupCents: &setup, SSHKeyID: keyID}},
		key:    map[string]any{"id": keyID, "project_id": projectID, "disabled": false},
		option: map[string]any{"id": optionID, "private_network": map[string]any{}, "enabled": false, "manageable": true, "subscription_period": "monthly", "price": money(5)},
	}
	f.offer = map[string]any{"id": offerID, "zone": "fr-par-1", "name": f.params.OfferName, "enable": true, "stock": "available", "subscription_period": "monthly",
		"commitments_available": []map[string]any{{"period": "one_month"}}, "price_per_month": money(100), "fee": money(25), "options": []any{f.option}}
	api := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		reply := func(v any) {
			if err := json.NewEncoder(w).Encode(v); err != nil {
				t.Error(err)
			}
		}
		read := func(key string) orderRecord {
			v, err := readRecord(dir, key)
			var got orderRecord
			if err != nil || json.Unmarshal(v, &got) != nil || got.Name != node || got.Tag == "" ||
				got.Approval.SSHKeyID != keyID || got.ReservationID != reservationID {
				t.Errorf("missing or malformed %s", key)
			}
			return got
		}
		const base = "/baremetal/v1/zones/fr-par-1"
		const server = base + "/servers/" + serverID
		switch r.Method + " " + r.URL.Path {
		case "GET /vpc/v2/regions/fr-par/vpcs":
			reply(map[string]any{"total_count": 1, "vpcs": []any{map[string]any{"name": "production", "project_id": projectID, "id": keyID, "routing_enabled": scenario != "routing-off"}}})
		case "GET /vpc/v2/regions/fr-par/private-networks":
			reply(map[string]any{"total_count": 1, "private_networks": []any{map[string]any{"name": "production-private", "project_id": projectID, "vpc_id": keyID, "id": optionID, "dhcp_enabled": scenario != "dhcp-off"}}})
		case "GET /vpc/v2/regions/fr-par/private-networks/" + optionID:
			reply(map[string]any{"id": optionID, "subnets": []any{map[string]any{"subnet": "10.77.0.0/24"}}})
		case "GET /metadata":
			reply(map[string]string{"domain": "scw.eu", "partition": "scw", "platform": "external"})
		case "GET /iam/v1alpha1/ssh-keys/" + keyID:
			reply(f.key)
		case "GET " + base + "/offers/" + offerID:
			reply(f.offer)
		case "GET " + base + "/os/ubuntu":
			reply(map[string]any{"id": "ubuntu", "enabled": true, "custom_partitioning_supported": true})
		case "GET /ipam/v1/regions/fr-par/ips":
			reply(map[string]any{"total_count": 1, "ips": []any{map[string]any{"id": reservationID, "address": "10.77.0.11/32"}}})
		case "GET " + base + "/servers":
			if scenario == "existing" {
				r := read(receipt(node))
				reply(map[string]any{"total_count": 1, "servers": []any{delivery(r)}})
				return
			}
			if scenario == "untracked" {
				reply(map[string]any{"total_count": 1, "servers": []any{map[string]any{"id": serverID}}})
				return
			}
			reply(map[string]any{"total_count": 0, "servers": []any{}})
		case "POST " + base + "/servers":
			if f.orders.Add(1) > 1 {
				t.Error("duplicate order")
				w.WriteHeader(500)
				return
			}
			rec := read(pending)
			var req baremetal.CreateServerRequest
			want := []string{optionID}
			if f.params.Approval.OptionMode == "included" {
				want = nil
			}
			if json.NewDecoder(r.Body).Decode(&req) != nil || req.ProjectID == nil || *req.ProjectID != projectID || req.Name != node ||
				req.OfferID != offerID || !slices.Equal(req.OptionIDs, want) || req.CommitmentPeriod != "one_month" ||
				req.Install != nil || req.UserData != nil || !slices.Contains(req.Tags, rec.Tag) {
				t.Error("unexpected allocation payload")
			}
			switch scenario {
			case "lost":
				panic(http.ErrAbortHandler)
			case "redirect":
				http.Redirect(w, r, r.URL.Path, http.StatusTemporaryRedirect)
				return
			case "bad-id":
				reply(map[string]string{"id": "bad"})
				return
			case "receipt-failure":
				if err := os.WriteFile(filepath.Join(dir, receipt(node)), nil, 0600); err != nil {
					t.Error(err)
				}
			}
			reply(delivery(rec))
		case "GET " + server:
			rec := read(receipt(node))
			if rec.ServerID != serverID {
				t.Error("missing receipt before delivery poll")
			}
			got := delivery(rec)
			if scenario == "wrong-commitment" {
				got.Commitment.Period = "one_year"
			}
			reply(got)
		case "POST /baremetal/v3/zones/fr-par-1/servers/" + serverID + "/private-networks":
			f.attaches.Add(1)
			if read(receipt(node)).ServerID != serverID {
				t.Error("missing UUID before attach")
			}
			if scenario == "attach-failure" {
				w.WriteHeader(503)
				return
			}
			reply(map[string]any{})
		case "PATCH " + server:
			reply(delivery(read(receipt(node))))
		case "POST " + server + "/install":
			f.installs.Add(1)
			rec := read(receipt(node))
			var req baremetal.InstallServerRequest
			if rec.ServerID != serverID || json.NewDecoder(r.Body).Decode(&req) != nil || !slices.Equal(req.SSHKeyIDs, []string{keyID}) {
				t.Error("install must use only the approved key after a durable receipt")
			}
			if scenario == "install-lost" {
				panic(http.ErrAbortHandler)
			}
			reply(delivery(rec))
		default:
			t.Errorf("unexpected SDK request %s %s", r.Method, r.URL.Path)
			w.WriteHeader(404)
		}
	}))
	t.Cleanup(api.Close)
	core, err := scw.NewClient(scw.WithAPIURL(api.URL), scw.WithDefaultProjectID(projectID), scw.WithHTTPClient(providerHTTPClient()))
	if err != nil {
		t.Fatal(err)
	}
	f.client = &Client{Core: core, VPC: vpc.NewAPI(core), IAM: iam.NewAPI(core), IPAM: ipam.NewAPI(core), Baremetal: baremetal.NewAPI(core)}
	return f
}

func delivery(r orderRecord) *baremetal.Server {
	return &baremetal.Server{ID: serverID, Name: r.Name, ProjectID: r.Project, OfferID: r.Approval.OfferID, Zone: r.Zone,
		Status: baremetal.ServerStatusReady, Tags: []string{"rawkode-cloud", r.Tag}, Commitment: &baremetal.ServerCommitment{Period: "one_month"}}
}

func (f *orderFixture) order() error {
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_, err := OrderServer(ctx, f.client, f.params)
	return err
}

func TestOrderRefusals(t *testing.T) {
	for scenario, change := range map[string]func(*orderFixture){
		"untracked":        func(f *orderFixture) {},
		"missing-key":      func(f *orderFixture) { f.params.Approval.SSHKeyID = "" },
		"multiple-keys":    func(f *orderFixture) { f.params.Approval.SSHKeyID = keyID + "," + optionID },
		"wrong-key":        func(f *orderFixture) { f.key["id"] = optionID },
		"wrong-project":    func(f *orderFixture) { f.key["project_id"] = offerID },
		"disabled-key":     func(f *orderFixture) { f.key["disabled"] = true },
		"absent-cap":       func(f *orderFixture) { f.params.Approval.MaxSetupCents = nil },
		"hourly":           func(f *orderFixture) { f.offer["subscription_period"] = "hourly" },
		"wrong-commitment": func(f *orderFixture) { f.offer["commitments_available"] = []any{} },
		"stale-offer":      func(f *orderFixture) { f.offer["id"] = optionID },
		"wrong-option":     func(f *orderFixture) { f.option["id"] = offerID },
		"not-private":      func(f *orderFixture) { delete(f.option, "private_network") },
		"ambiguous-option": func(f *orderFixture) { f.offer["options"] = []any{f.option, f.option} },
		"unapproved-extra": func(f *orderFixture) {
			f.offer["options"] = []any{f.option, map[string]any{"enabled": true, "price": money(1)}}
		},
		"mode-changed":         func(f *orderFixture) { f.option["enabled"] = true },
		"unknown-rate":         func(f *orderFixture) { delete(f.offer, "price_per_month") },
		"missing-fee":          func(f *orderFixture) { delete(f.offer, "fee") },
		"incomplete-money":     func(f *orderFixture) { delete(f.option["price"].(map[string]any), "units") },
		"unknown-currency":     func(f *orderFixture) { f.option["price"].(map[string]any)["currency_code"] = "USD" },
		"over-monthly-by-nano": func(f *orderFixture) { f.option["price"].(map[string]any)["nanos"] = 1 },
		"over-setup":           func(f *orderFixture) { f.offer["fee"] = money(26) },
		"negative":             func(f *orderFixture) { f.option["price"] = money(-1) },
		"overflow":             func(f *orderFixture) { f.offer["price_per_month"] = money(1 << 62) },
	} {
		t.Run(scenario, func(t *testing.T) {
			f := orderFixtureFor(t, scenario)
			change(f)
			if err := f.order(); err == nil || f.orders.Load() != 0 {
				t.Fatalf("expected zero orders, got %v", err)
			}
			if _, err := os.Lstat(filepath.Join(f.dir, pending)); !os.IsNotExist(err) {
				t.Fatal("unexpected intent")
			}
		})
	}
}

func TestInterruptedOrder(t *testing.T) {
	for _, scenario := range []string{"lost", "redirect", "bad-id", "receipt-failure", "wrong-commitment", "attach-failure", "install-lost"} {
		t.Run(scenario, func(t *testing.T) {
			f := orderFixtureFor(t, scenario)
			if err := f.order(); err == nil || f.orders.Load() != 1 {
				t.Fatalf("expected one interrupted create: %v", err)
			}
			if _, err := readRecord(f.dir, pending); err != nil {
				t.Fatal(err)
			}
			for _, name := range []string{node, "production-control-plane-02"} {
				f.params.Name = name
				if err := f.order(); err == nil || !strings.Contains(err.Error(), pending) {
					t.Fatalf("retry allowed: %v", err)
				}
			}
			if f.orders.Load() != 1 || (scenario != "install-lost" && f.installs.Load() != 0) || (scenario != "install-lost" && scenario != "attach-failure" && f.attaches.Load() != 0) {
				t.Fatal("unexpected retry or unsafe attach/install")
			}
		})
	}
}

func TestApprovedOrder(t *testing.T) {
	for _, mode := range []string{"paid", "included"} {
		t.Run(mode, func(t *testing.T) {
			f := orderFixtureFor(t, mode)
			if mode == "included" {
				f.params.Approval.OptionMode = mode
				f.option["enabled"] = true
				f.option["price"] = money(0)
			}
			if err := f.order(); err != nil {
				t.Fatal(err)
			}
			if _, err := os.Lstat(filepath.Join(f.dir, pending)); !os.IsNotExist(err) {
				t.Fatal("pending after confirmed install")
			}
			if err := f.order(); err == nil || f.orders.Load() != 1 || f.attaches.Load() != 1 || f.installs.Load() != 1 {
				t.Fatal("duplicate order or missing installation")
			}
		})
	}
}

func TestPreviousAllocationMustMatch(t *testing.T) {
	f := orderFixtureFor(t, "existing")
	r := orderRecord{Project: projectID, Name: node, Zone: f.params.Zone, Tag: "rkc-reviewed", ServerID: serverID,
		Approval: f.params.Approval, ReservationID: reservationID}
	if err := persist(f.dir, receipt(node), r); err != nil {
		t.Fatal(err)
	}
	if err := CheckOrderJournal(projectID, "production-control-plane-02"); err != nil {
		t.Fatal(err)
	}
	if err := checkFleet(t.Context(), f.client, f.dir, projectID, f.params.Zone); err != nil {
		t.Fatal(err)
	}
	s := delivery(r)
	s.ID = keyID
	if r.matches(s) {
		t.Fatal("accepted different provider UUID")
	}
	s = delivery(r)
	s.Tags = nil
	if r.matches(s) {
		t.Fatal("accepted missing order tag")
	}
	if err := persist(f.dir, receipt("production-control-plane-02"), orderRecord{Name: "production-control-plane-02", ServerID: optionID, Zone: f.params.Zone, Project: projectID}); err != nil {
		t.Fatal(err)
	}
	if err := checkFleet(t.Context(), f.client, f.dir, projectID, f.params.Zone); err == nil {
		t.Fatal("accepted stale inventory")
	}
}

func TestExclusiveOrderClaim(t *testing.T) {
	f := orderFixtureFor(t, "race")
	errs := make(chan error, 2)
	for i := range 2 {
		go func() {
			errs <- claimOrder(f.dir, &orderRecord{Name: fmt.Sprintf("production-control-plane-%02d", i+1)})
		}()
	}
	if (<-errs == nil) == (<-errs == nil) {
		t.Fatal("need exactly one successful claim")
	}
}

func TestNetworkReview(t *testing.T) {
	for _, scenario := range []string{"ok", "dhcp-off", "routing-off", "foreign"} {
		t.Run(scenario, func(t *testing.T) {
			f := orderFixtureFor(t, scenario)
			ips := []string{"10.77.0.11", "10.77.0.12", "10.77.0.13"}
			if scenario == "foreign" {
				ips[2] = "10.78.0.13"
			}
			id, err := ReviewNetwork(t.Context(), f.client, scw.ZoneFrPar1, projectID, "production", "production-private", ips)
			if (err == nil) != (scenario == "ok") || (err == nil && id != optionID) {
				t.Fatalf("%q: %v", id, err)
			}
		})
	}
}

func TestReviewBeforeOrder(t *testing.T) {
	for _, scenario := range []string{"ok", "price", "disk", "pending", "lost"} {
		t.Run(scenario, func(t *testing.T) {
			f := orderFixtureFor(t, scenario)
			review, err := ReviewOrder(t.Context(), f.client, f.params)
			if err != nil {
				t.Fatal(err)
			}
			monthly, setup := review.Cost()
			entries, err := os.ReadDir(f.dir)
			if err != nil || len(entries) != 1 || f.orders.Load() != 0 || monthly != 105_000_000_000 || setup != 25_000_000_000 || review.Reservation() != reservationID {
				t.Fatal("read-only review changed state or returned the wrong quote")
			}
			f.params.Reviewed = review
			switch scenario {
			case "price":
				f.offer["price_per_month"] = money(99) // still under cap
			case "disk":
				f.params.PivotDataDisk = "/dev/nvme2n1"
			case "pending":
				if err := persist(f.dir, pending, orderRecord{}); err != nil {
					t.Fatal(err)
				}
			}
			err = f.order()
			if scenario == "ok" {
				if err != nil || f.orders.Load() != 1 || f.installs.Load() != 1 {
					t.Fatalf("expected reviewed order: %v", err)
				}
			} else if scenario == "lost" {
				if err == nil || CheckAuthority(projectID) == nil {
					t.Fatal("lost response did not block cluster creation")
				}
				if _, err := ReviewOrder(t.Context(), f.client, f.params); err == nil || f.orders.Load() != 1 || f.installs.Load() != 0 {
					t.Fatal("ambiguous order retried")
				}
			} else if err == nil || f.orders.Load() != 0 {
				t.Fatal("accepted a changed plan")
			}
		})
	}
}

func TestAuthoritySerializesPlans(t *testing.T) {
	orderFixtureFor(t, "ok")
	unlock, err := LockAuthority(projectID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := LockAuthority(projectID); err == nil {
		t.Fatal("concurrent preparation allowed")
	}
	if err := unlock(); err != nil {
		t.Fatal(err)
	}
	unlock, err = LockAuthority(projectID)
	if err != nil {
		t.Fatal(err)
	}
	defer unlock()
}
