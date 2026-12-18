// A local allocation fault injector. It cannot talk to Scaleway. The fields
// exercised here are the stable identity and safety flags, not the full SKU.
package main

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"

	"github.com/hashicorp/terraform-plugin-sdk/v2/diag"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/schema"
	"github.com/hashicorp/terraform-plugin-sdk/v2/plugin"
)

const stableID = "fr-par-1/55555555-5555-5555-5555-555555555555"

func main() { plugin.Serve(&plugin.ServeOpts{ProviderFunc: provider}) }
func provider() *schema.Provider {
	bin, err := os.Executable()
	if err != nil {
		panic(err)
	}
	dir := filepath.Dir(bin)
	record := filepath.Join(dir, "allocation.json")
	r := &schema.Resource{Schema: map[string]*schema.Schema{}, Importer: &schema.ResourceImporter{StateContext: schema.ImportStatePassthroughContext}}
	for _, key := range []string{"name", "zone", "project_id", "offer", "protected", "install_config_afterward"} {
		typ := schema.TypeString
		if key == "protected" || key == "install_config_afterward" {
			typ = schema.TypeBool
		}
		r.Schema[key] = &schema.Schema{Type: typ, Required: true, ForceNew: true}
	}
	r.CreateContext = func(_ context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
		if !d.Get("protected").(bool) || !d.Get("install_config_afterward").(bool) {
			return diag.Errorf("unsafe fixture order")
		}
		file, err := os.OpenFile(filepath.Join(dir, "orders"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
		if err != nil {
			return diag.FromErr(err)
		}
		defer file.Close()
		if _, err = file.WriteString("allocation\n"); err != nil {
			return diag.FromErr(err)
		}
		attrs := map[string]any{"id": stableID}
		for k := range r.Schema {
			attrs[k] = d.Get(k)
		}
		data, err := json.Marshal(attrs)
		if err != nil {
			return diag.FromErr(err)
		}
		if err = os.WriteFile(record, data, 0600); err != nil {
			return diag.FromErr(err)
		}
		// Successful remote allocation, lost reply before d.SetId().
		return diag.Errorf("simulated loss of acknowledgement")
	}
	r.ReadContext = func(_ context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
		data, err := os.ReadFile(record)
		var attrs map[string]any
		if err != nil || json.Unmarshal(data, &attrs) != nil || attrs["id"] != d.Id() {
			return diag.Errorf("unverified provider ID")
		}
		for k := range r.Schema {
			if err := d.Set(k, attrs[k]); err != nil {
				return diag.FromErr(err)
			}
		}
		return nil
	}
	r.DeleteContext = func(context.Context, *schema.ResourceData, any) diag.Diagnostics {
		return diag.Errorf("fixture deletion refused")
	}
	return &schema.Provider{ResourcesMap: map[string]*schema.Resource{"scaleway_baremetal_server": r}}
}
