package main

import (
	"context"
	"testing"

	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/schema"
)

func TestProviderContract(t *testing.T) {
	p := provider()
	if err := p.InternalValidate(); err != nil {
		t.Fatal(err)
	}
	if len(p.ResourcesMap) != 11 {
		t.Fatal("expected eleven resource types")
	}
	for name, res := range p.ResourcesMap {
		t.Run(name, func(t *testing.T) {
			d := schema.TestResourceDataRaw(t, res.Schema, map[string]any{})
			if !res.DeleteContext(context.Background(), d, nil).HasError() {
				t.Fatal("unexpected delete")
			}
			if name == "cloud_disks" || name == "cloud_peers" {
				if res.Importer != nil {
					t.Fatal("must revalidate local evidence")
				}
				return
			}
			d.SetId("malformed")
			if _, err := res.Importer.StateContext(context.Background(), d, nil); err == nil {
				t.Fatal("accepted unverified import")
			}
			mutable := name == "cloud_gateway" || name == "cloud_cilium" || name == "cloud_platform" || name == "cloud_warpgate"
			for key, attr := range res.Schema {
				if attr.ForceNew == (mutable && (key == "revision" || key == "platform_revision")) {
					t.Errorf("unsafe update semantics for %s", key)
				}
				if !attr.Required || attr.Sensitive || attr.Type != schema.TypeString || attr.ValidateFunc == nil {
					t.Errorf("unexpected public state field %s", key)
				}
			}
		})
	}
}
