// Local Terraform protocol provider for Cuenv. No cloud or cluster credentials
// are provider arguments, resource attributes, IDs, diagnostics or outputs.
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/hashicorp/terraform-plugin-sdk/v2/diag"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/schema"
	"github.com/hashicorp/terraform-plugin-sdk/v2/helper/validation"
	"github.com/hashicorp/terraform-plugin-sdk/v2/plugin"
)

func main() { plugin.Serve(&plugin.ServeOpts{ProviderFunc: provider}) }

type attributes map[string]string

const digest = "^[0-9a-f]{64}$"

const uuid = "[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}"

var constraints = attributes{
	"billing": "^three-EM-A610R-NVMe-fr-par-1-monthly$",
	"cp01_id": "^" + uuid + "$", "cp02_id": "^" + uuid + "$", "cp03_id": "^" + uuid + "$",
	"gateway_ip": "^[0-9.]+$", "host_key": "^SHA256:[a-zA-Z0-9+/]{43}$",
	"name": "^production-control-plane-0[123]$", "zone": "^fr-par-1$", "project_id": "^6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436$",
	"offer_id": "^" + uuid + "$", "option_id": "^" + uuid + "$",
	"option_mode": "^(paid|included)$", "commitment": "^one_month$",
	"monthly_cents": "^[1-9][0-9]{0,7}$", "setup_cents": "^(0|[1-9][0-9]{0,7})$", "network_id": "^" + uuid + "$", "ipam_id": "^" + uuid + "$",
	"cluster_ca": digest, "revision": digest, "image_sha256": digest,
	"slot": "^cp0[123]$", "server_id": "^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$",
	"write_approval": "^install-[0-9a-f-]{36}-[A-Za-z0-9._-]+$",
	"disk_serial":    "^[A-Za-z0-9._-]+$", "private_ip": "^10[.]([0-9]{1,3}[.]){2}[0-9]{1,3}$",
	"vlan":      "^[1-9][0-9]{0,3}$",
	"isolation": "^external-acl-confirmed$", "approval": "^initialize-empty-quorum$",
	"source_digest": digest,
	"schematic":     digest, "fingerprint": "^[a-zA-Z0-9+/]{43}=$",
}

type resource struct {
	kind    string
	fields  []string
	mutable bool
}

var kinds = []resource{
	{"install", []string{"slot", "server_id", "private_ip", "write_approval", "disk_serial", "vlan", "schematic", "image_sha256", "isolation"}, false},
	{"machine", []string{"slot", "server_id", "private_ip", "vlan", "schematic", "isolation", "fingerprint", "disk_serial", "image_sha256", "write_approval"}, false},
	{"etcd", []string{"approval"}, false},
	{"gateway", nil, true},
	{"cilium", nil, true},
	{"platform", []string{"source_digest"}, true},
	{"preflight", []string{"gateway_ip", "host_key", "billing"}, false},
	{"warpgate", []string{"source_digest", "gateway_ip", "host_key"}, true},
}

func provider() *schema.Provider {
	p := &schema.Provider{ResourcesMap: map[string]*schema.Resource{}}
	for _, r := range kinds {
		r.fields = append(r.fields, "cluster_ca", "revision")
		p.ResourcesMap["cloud_"+r.kind] = r.definition()
	}
	p.ResourcesMap["cloud_order"] = orderResource()
	p.ResourcesMap["cloud_disks"] = approvalResource("disks", "vlan", "disk_serial", "image_sha256", "schematic", "write_approval")
	p.ResourcesMap["cloud_peers"] = approvalResource("peers", "fingerprint")
	return p
}

func (r resource) definition() *schema.Resource {
	s := &schema.Resource{
		Schema:        map[string]*schema.Schema{},
		Importer:      &schema.ResourceImporter{StateContext: r.adopt},
		CreateContext: r.reconcile(true), ReadContext: r.read,
		DeleteContext: func(context.Context, *schema.ResourceData, any) diag.Diagnostics {
			return diag.Errorf("refusing deletion or replacement of cloud_%s, use explicit recovery procedures", r.kind)
		},
	}
	for _, k := range r.fields {
		s.Schema[k] = &schema.Schema{Type: schema.TypeString, Required: true, ForceNew: !(r.mutable && (k == "revision" || k == "source_digest")),
			ValidateFunc: validation.StringMatch(regexp.MustCompile(constraints[k]), "invalid reviewed "+k)}
	}
	if r.mutable {
		s.UpdateContext = schema.UpdateContextFunc(r.reconcile(false))
	}
	return s
}

func (r resource) config(d *schema.ResourceData) attributes {
	a := attributes{}
	for _, k := range r.fields {
		a[k] = d.Get(k).(string)
	}
	return a
}

func (r resource) id(a attributes) string {
	if a["server_id"] != "" {
		return a["server_id"]
	}
	return a["cluster_ca"]
}

// Read the declared, public configuration from the import argument. Cuenv
// follows ImportResourceState with ReadResource before committing the import.
func (r resource) adopt(ctx context.Context, d *schema.ResourceData, _ any) ([]*schema.ResourceData, error) {
	var a attributes
	if json.Unmarshal([]byte(d.Id()), &a) != nil || len(a) != len(r.fields) {
		return nil, fmt.Errorf("import expects the exact public resource configuration as JSON")
	}
	for _, k := range r.fields {
		if !regexp.MustCompile(constraints[k]).MatchString(a[k]) {
			return nil, fmt.Errorf("invalid import field %s", k)
		}
		if err := d.Set(k, a[k]); err != nil {
			return nil, err
		}
	}
	d.SetId(r.id(a))
	if r.observe(ctx, a, "read") != "ready" {
		return nil, fmt.Errorf("cannot adopt an unverified cloud_%s", r.kind)
	}
	return []*schema.ResourceData{d}, nil
}

// Only the adjacent reviewed adapter can be invoked. Run it with a per-action
// allowlist. Never relay subprocess output into a plugin diagnostic or a log.
func (r resource) invoke(ctx context.Context, a attributes, op string) string {
	if (r.kind == "install" || r.kind == "machine") && a["write_approval"] != "install-"+a["server_id"]+"-"+a["disk_serial"] {
		return ""
	}
	bin, err := os.Executable()
	if err != nil {
		return ""
	}
	adapter := "ops/resource.sh"
	if r.kind == "order" {
		adapter = "ops/order.sh"
	}
	cmd := exec.CommandContext(ctx, "bash", adapter, r.kind, op)
	cmd.Dir = filepath.Dir(filepath.Dir(bin))
	allow := []string{"HOME", "PATH", "TMPDIR", "SSL_CERT_FILE", "SSL_CERT_DIR"}
	if r.kind == "disks" || r.kind == "peers" {
		adapter = "ops/evidence.sh"
		cmd = exec.CommandContext(ctx, "bash", adapter, r.kind)
		cmd.Dir = filepath.Dir(filepath.Dir(bin))
	} else if r.kind != "order" {
		allow = append(allow, "TALOS_SECRETS_YAML")
	}
	if a["slot"] != "" || r.kind == "disks" || r.kind == "preflight" {
		allow = append(allow, "SCW_ACCESS_KEY", "SCW_SECRET_KEY", "SCW_DEFAULT_ORGANIZATION_ID", "SCW_DEFAULT_PROJECT_ID")
	}
	if op == "apply" && r.kind == "platform" {
		allow = append(allow, "ESO_CLIENT_ID", "ESO_CLIENT_SECRET")
	}
	for _, k := range allow {
		if v, ok := os.LookupEnv(k); ok {
			cmd.Env = append(cmd.Env, k+"="+v)
		}
	}
	for k, v := range a {
		cmd.Env = append(cmd.Env, "REVIEWED_"+strings.ToUpper(k)+"="+v)
	}
	out, err := cmd.Output()
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(out))
}

func (r resource) observe(ctx context.Context, a attributes, phase string) string {
	switch s := r.invoke(ctx, a, phase); s {
	case "ready", "absent", "drift":
		return s
	}
	return "unknown"
}

func (r resource) read(ctx context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
	a := r.config(d)
	if d.Id() != r.id(a) {
		return diag.Errorf("cloud_%s identity mismatch", r.kind)
	}
	switch r.observe(ctx, a, "read") {
	case "ready":
		return nil
	case "absent", "drift":
		if r.mutable {
			// Reflect repairable drift in the observed revision. Never forget a
			// commissioned identity, especially on transport/authentication failure.
			if err := d.Set("revision", strings.Repeat("0", 64)); err != nil {
				return diag.FromErr(err)
			}
			return nil
		}
	}
	return diag.Errorf("cannot verify cloud_%s, inspect identity, access and health before continuing", r.kind)
}

func (r resource) reconcile(create bool) schema.CreateContextFunc {
	return func(ctx context.Context, d *schema.ResourceData, _ any) diag.Diagnostics {
		a := r.config(d)
		status := r.observe(ctx, a, "preflight")
		if status == "unknown" || (!r.mutable && status != "absent") || (create && status == "ready") {
			return diag.Errorf("unsafe or existing cloud_%s, verify preconditions or import the existing object", r.kind)
		}
		if status != "ready" && r.invoke(ctx, a, "apply") != "applied" {
			return diag.Errorf("cloud_%s apply incomplete, inspect remote state before retry or import", r.kind)
		}
		// Retry observations, never the mutation. A lost response is ambiguous.
		until := time.Now().Add(12 * time.Minute)
		for {
			if r.observe(ctx, a, "read") == "ready" {
				d.SetId(r.id(a))
				return nil
			}
			if time.Now().After(until) {
				return diag.Errorf("cloud_%s is not verified, inspect before retry", r.kind)
			}
			select {
			case <-ctx.Done():
				return diag.Errorf("verification interrupted")
			case <-time.After(5 * time.Second):
			}
		}
	}
}
