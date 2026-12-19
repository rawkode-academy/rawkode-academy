package scaleway

import (
	"context"
	"fmt"
	"net/http"
	"net/url"

	baremetal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v1"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

// OrderApproval binds one pool to exact provider identities, one month and
// explicit per-server caps. A missing setup fee limit is different from zero.
type OrderApproval struct {
	OfferID                string  `yaml:"offerID"`
	PrivateNetworkOptionID string  `yaml:"privateNetworkOptionID"`
	OptionMode             string  `yaml:"optionMode"`
	Commitment             string  `yaml:"commitment"`
	MaxMonthlyCents        *uint32 `yaml:"maxMonthlyCents"`
	MaxSetupCents          *uint32 `yaml:"maxSetupCents"`
	SSHKeyID               string  `yaml:"sshKeyID"`
}

func (a OrderApproval) Validate(cycle string) error {
	if !validID(a.SSHKeyID) {
		return fmt.Errorf("orderApproval.sshKeyID must be one approved project SSH key UUID")
	}
	if cycle != "monthly" || a.Commitment != "one_month" ||
		!validID(a.OfferID) || !validID(a.PrivateNetworkOptionID) ||
		(a.OptionMode != "included" && a.OptionMode != "paid") ||
		a.MaxMonthlyCents == nil || *a.MaxMonthlyCents == 0 || a.MaxSetupCents == nil {
		return fmt.Errorf("orderApproval requires exact offer and private option UUIDs, mode, monthly billing, one_month commitment and both EUR ceilings")
	}
	return nil
}

// The generated SDK's non-pointer units and nanos turn missing values into
// zero. Decode the same v1 GET through the SDK with explicit field presence.
type price struct {
	Currency string `json:"currency_code"`
	Units    *int64 `json:"units"`
	Nanos    *int32 `json:"nanos"`
}

func (v price) nanosWithin(cents uint32) (int64, error) {
	limit := int64(cents) * 10_000_000
	if v.Currency != "EUR" || v.Units == nil || v.Nanos == nil ||
		*v.Units < 0 || *v.Units > limit/1_000_000_000 ||
		*v.Nanos < 0 || *v.Nanos >= 1_000_000_000 {
		return 0, fmt.Errorf("missing, invalid or over-limit EUR price")
	}
	n := *v.Units*1_000_000_000 + int64(*v.Nanos)
	if n > limit {
		return 0, fmt.Errorf("EUR ceiling exceeded")
	}
	return n, nil
}

type quote struct {
	MonthlyNanoEUR int64
	SetupNanoEUR   int64
}

func getQuote(ctx context.Context, client *Client, p ProvisionParams) (quote, error) {
	a := p.Approval
	var offer struct {
		ID          string                      `json:"id"`
		Name        string                      `json:"name"`
		Zone        scw.Zone                    `json:"zone"`
		Enable      bool                        `json:"enable"`
		Stock       baremetal.OfferStock        `json:"stock"`
		Period      string                      `json:"subscription_period"`
		Commitments []baremetal.OfferCommitment `json:"commitments_available"`
		Monthly     price                       `json:"price_per_month"`
		Fee         price                       `json:"fee"`
		Options     []struct {
			ID         string                          `json:"id"`
			Period     string                          `json:"subscription_period"`
			Network    *baremetal.PrivateNetworkOption `json:"private_network"`
			Enabled    *bool                           `json:"enabled"`
			Manageable bool                            `json:"manageable"`
			Price      price                           `json:"price"`
		} `json:"options"`
	}
	req := &scw.ScalewayRequest{Method: http.MethodGet, Path: "/baremetal/v1/zones/" + url.PathEscape(string(p.Zone)) + "/offers/" + a.OfferID}
	if err := client.Core.Do(req, &offer, scw.WithContext(ctx)); err != nil {
		return quote{}, fmt.Errorf("read current Scaleway offer: %w", err)
	}
	if offer.ID != a.OfferID || offer.Name != p.OfferName || offer.Zone != p.Zone || !offer.Enable ||
		offer.Period != "monthly" || (offer.Stock != baremetal.OfferStockAvailable && offer.Stock != baremetal.OfferStockLow) {
		return quote{}, fmt.Errorf("approved monthly offer unavailable or changed")
	}
	months := 0
	for _, c := range offer.Commitments {
		if c.Period == baremetal.CommitmentPeriodOneMonth {
			months++
		}
	}
	if months != 1 {
		return quote{}, fmt.Errorf("missing or ambiguous one-month commitment")
	}
	// Budget for the full advertised rates without assuming discounts.
	monthly, err := offer.Monthly.nanosWithin(*a.MaxMonthlyCents)
	if err != nil || monthly == 0 {
		return quote{}, fmt.Errorf("invalid or over-limit monthly rate")
	}
	setup, err := offer.Fee.nanosWithin(*a.MaxSetupCents)
	if err != nil {
		return quote{}, fmt.Errorf("setup fee: %w", err)
	}
	found := false
	for _, o := range offer.Options {
		if o.ID != a.PrivateNetworkOptionID {
			if o.Enabled == nil {
				return quote{}, fmt.Errorf("unknown default option status")
			}
			if *o.Enabled {
				if _, err := o.Price.nanosWithin(0); err != nil || o.Network != nil {
					return quote{}, fmt.Errorf("unreviewed network or chargeable default option")
				}
			}
			continue
		}
		if found || o.Network == nil || o.Period != "monthly" || o.Enabled == nil {
			return quote{}, fmt.Errorf("invalid or ambiguous private network option")
		}
		found = true
		cost, err := o.Price.nanosWithin(*a.MaxMonthlyCents)
		if err != nil || (a.OptionMode == "included" && (!*o.Enabled || cost != 0)) ||
			(a.OptionMode == "paid" && (*o.Enabled || !o.Manageable)) {
			return quote{}, fmt.Errorf("unapproved private network mode or price")
		}
		monthly += cost
	}
	if !found || monthly > int64(*a.MaxMonthlyCents)*10_000_000 {
		return quote{}, fmt.Errorf("missing private network option or combined monthly ceiling exceeded")
	}
	return quote{MonthlyNanoEUR: monthly, SetupNanoEUR: setup}, nil
}
