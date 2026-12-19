package main

import (
	"context"
	"encoding/json"
	"errors"
	"regexp"

	"github.com/hashicorp/terraform-plugin-sdk/v2/diag"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/schema"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/validation"
)

// The stock provider can retry a paid create after losing its reply. Own the
// create boundary and hold a durable claim across failure and state loss.
func orderResource() *schema.Resource {
	r := resource{kind: "order", fields: []string{"slot", "name", "zone", "project_id", "offer_id", "option_id", "option_mode", "commitment", "monthly_cents", "setup_cents", "network_id", "ipam_id", "private_ip"}}
	s := r.definition()
	// Scaleway Terraform IDs include the region. The v1 API takes bare UUIDs.
	for _, key := range []string{"network_id", "ipam_id"} {
		s.Schema[key].ValidateFunc = validation.StringMatch(regexp.MustCompile("^(fr-par/)?"+uuid+"$"), "invalid regional ID")
	}
	s.CreateContext = func(ctx context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
		a := r.config(d)
		id := r.invoke(ctx, a, "allocate")
		if !regexp.MustCompile(constraints["server_id"]).MatchString(id) {
			return diag.Errorf("order refused or outcome unknown. Inspect the durable intent and live server. Import the exact verified allocation before resuming")
		}
		d.SetId(id)
		return nil
	}
	s.ReadContext = func(ctx context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
		a := r.config(d)
		a["server_id"] = d.Id()
		if r.invoke(ctx, a, "inspect") != "ready" {
			return diag.Errorf("cannot verify protected server, order receipt and attachment")
		}
		return nil
	}
	s.Importer = &schema.ResourceImporter{StateContext: func(ctx context.Context, d *schema.ResourceData, _ any) ([]*schema.ResourceData, error) {
		var a attributes
		invalid := errors.New("provide exact public order configuration plus server_id matching the intent tag and inventory")
		if json.Unmarshal([]byte(d.Id()), &a) != nil || len(a) != len(r.fields)+1 {
			return nil, invalid
		}
		for _, k := range append(r.fields, "server_id") {
			pattern := constraints[k]
			if k == "network_id" || k == "ipam_id" {
				pattern = "^(fr-par/)?" + uuid + "$"
			}
			if !regexp.MustCompile(pattern).MatchString(a[k]) {
				return nil, invalid
			}
			if k != "server_id" {
				if err := d.Set(k, a[k]); err != nil {
					return nil, invalid
				}
			}
		}
		if r.invoke(ctx, a, "adopt") != "ready" {
			return nil, invalid
		}
		d.SetId(a["server_id"])
		return []*schema.ResourceData{d}, nil
	}}
	return s
}
