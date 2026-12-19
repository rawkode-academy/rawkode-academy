package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"time"

	"github.com/hashicorp/terraform-plugin-sdk/v2/diag"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/schema"
)

// A disk serial and a maintenance key do not exist when the order is planned.
// Wait for independently approved public evidence, never for a key learned
// from the peer itself. Only these typed outputs are passed to consumers.
var slots = []string{"cp01", "cp02", "cp03"}

func approvalResource(stage string, keys ...string) *schema.Resource {
	r := resource{kind: stage, fields: []string{"cluster_ca"}}
	for _, slot := range slots {
		r.fields = append(r.fields, slot+"_id")
	}
	s := r.definition()
	for _, slot := range slots {
		for _, key := range keys {
			s.Schema[slot+"_"+key] = &schema.Schema{Type: schema.TypeString, Computed: true}
		}
	}
	reconcile := func(create bool) schema.CreateContextFunc {
		return func(ctx context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
			home, err := os.UserHomeDir()
			if err != nil {
				return diag.Errorf("provisioning home required")
			}
			path := filepath.Join(home, ".local/state/rawkode-cloud", stage+".json")
			if create {
				_, noApproval := os.Lstat(path)
				_, noReview := os.Lstat(filepath.Join(filepath.Dir(path), stage+".review.json"))
				if os.IsNotExist(noApproval) && os.IsNotExist(noReview) && r.invoke(ctx, r.config(d), "propose") != "proposed" {
					return diag.Errorf("could not prepare %s.review.json in the commissioning ledger. Check order receipts, rescue boot and independently verified SSH keys before resuming", stage)
				}
			}
			deadline := time.Now().Add(15 * time.Minute)
			var data []byte
			for {
				info, statErr := os.Lstat(path)
				if statErr == nil && info.Mode().IsRegular() && info.Mode().Perm() == 0600 {
					data, err = os.ReadFile(path)
					if err == nil {
						break
					}
				}
				if !create || !os.IsNotExist(statErr) || time.Now().After(deadline) {
					return diag.Errorf("supply verified %s.json (0600) in the commissioning ledger, then resume cuenv infra apply", stage)
				}
				select {
				case <-ctx.Done():
					return diag.FromErr(ctx.Err())
				case <-time.After(3 * time.Second):
				}
			}
			values, err := approvalValues(data, r.config(d), keys)
			if err != nil {
				return diag.Errorf("refused %s.json: %s", stage, err)
			}
			for name, value := range values {
				if !create && d.Get(name) != value {
					return diag.Errorf("immutable %s approval changed for %s", stage, name)
				}
				if err := d.Set(name, value); err != nil {
					return diag.FromErr(err)
				}
			}
			d.SetId(stage + "-" + d.Get("cluster_ca").(string))
			return nil
		}
	}
	s.CreateContext = reconcile(true)
	s.ReadContext = schema.ReadContextFunc(reconcile(false))
	// A lost approval checkpoint has no external effect. Revalidate on create.
	s.Importer = nil
	return s
}

func approvalValues(data []byte, cfg attributes, keys []string) (attributes, error) {
	var rows map[string]attributes
	if json.Unmarshal(data, &rows) != nil || len(rows) != len(slots) {
		return nil, fmt.Errorf("expected three control planes")
	}
	out := attributes{}
	seen := map[string]bool{}
	for _, slot := range slots {
		row := rows[slot]
		id := cfg[slot+"_id"]
		if len(row) != len(keys)+1 || id == "" || row["server_id"] != id || seen[id] {
			return nil, fmt.Errorf("wrong or duplicate server for %s", slot)
		}
		seen[id] = true
		for _, key := range keys {
			v := row[key]
			if !regexp.MustCompile(constraints[key]).MatchString(v) {
				return nil, fmt.Errorf("invalid %s for %s", key, slot)
			}
			if key == "fingerprint" || key == "disk_serial" {
				if seen[v] {
					return nil, fmt.Errorf("duplicate %s", key)
				}
				seen[v] = true
			}
			if key == "write_approval" && v != "install-"+id+"-"+row["disk_serial"] {
				return nil, fmt.Errorf("wrong disk confirmation for %s", slot)
			}
			out[slot+"_"+key] = v
		}
	}
	return out, nil
}
