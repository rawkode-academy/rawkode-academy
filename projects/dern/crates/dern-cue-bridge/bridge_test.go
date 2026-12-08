package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func callOverlay(t *testing.T, req OverlayEvalRequest) BridgeResponse {
	t.Helper()
	b, err := json.Marshal(req)
	if err != nil {
		t.Fatalf("marshal request: %v", err)
	}
	raw := evalOverlayRoundTripForTest(string(b))
	if raw == "" {
		t.Fatal("cue_eval_overlay returned empty/nil response")
	}
	var resp BridgeResponse
	if err := json.Unmarshal([]byte(raw), &resp); err != nil {
		t.Fatalf("unmarshal response: %v\nraw: %s", err, raw)
	}
	return resp
}

func TestOverlayWorksPurelyInMemoryWithZeroDiskWrites(t *testing.T) {
	// Point TMPDIR and HOME to a non-existent unwritable directory so any
	// accidental temp-file or cache-dir write fails immediately, and verify
	// working directory stays clean with no cue.mod on disk.
	tmp := t.TempDir()
	missing := filepath.Join(tmp, "does-not-exist", "blocked")
	t.Setenv("TMPDIR", missing)
	t.Setenv("XDG_CACHE_HOME", missing)
	t.Setenv("CUE_CACHE_DIR", missing)
	t.Setenv("HOME", missing)

	wd, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(wd, "cue.mod")); !os.IsNotExist(err) {
		t.Fatalf("expected no cue.mod on disk in %s", wd)
	}

	req := OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"vault.cue": `package vault
import (
	"net"
	"strings"
)
#Database: {
	user: string & !=""
	password: string & !=""
	host: string & !=""
	port: *"5432" | =~"^[0-9]{1,5}$"
	name: string & !=""
	scheme: *"postgres" | "mysql" | "mongodb"
	let _u = strings.Replace(net.QueryEscape(user), "+", "%20", -1)
	let _p = strings.Replace(net.QueryEscape(password), "+", "%20", -1)
	let _h = strings.Replace(net.QueryEscape(host), "+", "%20", -1)
	let _n = strings.Replace(net.QueryEscape(name), "+", "%20", -1)
	url: "\(scheme)://\(_u):\(_p)@\(_h):\(port)/\(_n)"
}
env: DATABASE_URL: items.db.url
`,
			"zz_dern_items.cue": `package vault
items: {
	"db": #Database & {
		user: "app@x",
		password: "p?sslmode=disable",
		host: "db.internal",
		name: "prod#frag",
	}
}
`,
		},
	}

	resp := callOverlay(t, req)
	if resp.Error != nil {
		t.Fatalf("unexpected error: %+v", resp.Error)
	}
	if resp.Ok == nil {
		t.Fatal("expected ok payload")
	}

	var out OverlayResult
	if err := json.Unmarshal(*resp.Ok, &out); err != nil {
		t.Fatalf("unmarshal ok: %v", err)
	}
	var root map[string]interface{}
	if err := json.Unmarshal(out.Instances["."], &root); err != nil {
		t.Fatalf("unmarshal instance: %v", err)
	}
	envMap := root["env"].(map[string]interface{})
	want := "postgres://app%40x:p%3Fsslmode%3Ddisable@db.internal:5432/prod%23frag"
	if envMap["DATABASE_URL"] != want {
		t.Fatalf("got %q, want %q", envMap["DATABASE_URL"], want)
	}

	// Verify zero files were created in tmp.
	entries, err := os.ReadDir(tmp)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 0 {
		t.Fatalf("expected 0 entries on disk, found %d", len(entries))
	}
}

func TestExternalRegistryDisabledByDefaultAndRequiresSumCue(t *testing.T) {
	req := OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": `module: "dern.local/vault@v0"
language: version: "v0.13.0"
deps: {
	"example.com/shared@v0": v: "v0.1.0"
}
`,
			"vault.cue": "package vault\nimport \"example.com/shared\"\nx: shared.Val\n",
		},
	}

	resp := callOverlay(t, req)
	if resp.Error == nil {
		t.Fatal("expected error when external registry is disabled")
	}
	if resp.Error.Code != ErrorCodeRegistryDeny {
		t.Fatalf("got error code %s (%s), want %s", resp.Error.Code, resp.Error.Message, ErrorCodeRegistryDeny)
	}

	// Enabling AllowRegistry without cue.mod/sum.cue must still fail.
	req.AllowRegistry = true
	resp = callOverlay(t, req)
	if resp.Error == nil {
		t.Fatal("expected error when cue.mod/sum.cue is missing")
	}
	if resp.Error.Code != ErrorCodeRegistryInit {
		t.Fatalf("got error code %s (%s), want %s", resp.Error.Code, resp.Error.Message, ErrorCodeRegistryInit)
	}
}

func TestOutputLimitAndTimeout(t *testing.T) {
	// Output limit check.
	req := OverlayEvalRequest{
		PackageName:    "vault",
		MaxOutputBytes: 64,
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"vault.cue":          "package vault\nbig: \"" + strings.Repeat("a", 512) + "\"\n",
		},
	}
	resp := callOverlay(t, req)
	if resp.Error == nil || resp.Error.Code != ErrorCodeOutputLimit {
		t.Fatalf("expected output limit error, got %+v", resp.Error)
	}

	// Exponential CUE disjunction / timeout check.
	var sb strings.Builder
	sb.WriteString("package vault\n")
	sb.WriteString("a0: {x: 1} | {y: 2}\n")
	for i := 1; i <= 24; i++ {
		sb.WriteString("a")
		sb.WriteByte(byte('a' + (i % 26)))
		sb.WriteString(": (a0 & a0)\n")
	}
	// Make a genuinely deep disjunction chain: d_k: (d_{k-1} & {k: 1}) | (d_{k-1} & {k: 2})
	var bomb strings.Builder
	bomb.WriteString("package vault\n")
	bomb.WriteString("d0: {}\n")
	for i := 1; i <= 22; i++ {
		prev := "d" + string(rune('0'+i-1))
		if i-1 >= 10 {
			prev = "d" + string(rune('a'+i-1-10))
		}
		cur := "d" + string(rune('0'+i))
		if i >= 10 {
			cur = "d" + string(rune('a'+i-10))
		}
		bomb.WriteString(cur + ": (" + prev + " & {\"f" + cur + "\": 1}) | (" + prev + " & {\"f" + cur + "\": 2})\n")
	}
	respTimeout := callOverlay(t, OverlayEvalRequest{
		PackageName: "vault",
		TimeoutMs:   50,
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"vault.cue":          bomb.String(),
		},
	})
	if respTimeout.Error == nil {
		t.Fatal("expected timeout or limit error on disjunction bomb")
	}
}

func TestCreditCardLuhnAndNonConcreteMissingField(t *testing.T) {
	typesCue := `package vault
import (
	"list"
	"strconv"
	"strings"
)
#Login: {
	username?: string
	password:  string & !=""
}
#CreditCard: {
	holder: string & !=""
	number: string & =~"^[0-9]( ?[0-9]){11,18}$" & =~"[1-9]"
	let _digits = [for c in strings.Split(strings.Replace(number, " ", "", -1), "") { strconv.Atoi(c) }]
	let _dbl = [0, 2, 4, 6, 8, 1, 3, 5, 7, 9]
	let _sum = list.Sum([for i, d in _digits { [d, _dbl[d]][mod(len(_digits)-1-i, 2)] }])
	_luhn:  0 & mod(_sum, 10)
	expiry: =~"^(0[1-9]|1[0-2])/[0-9]{2}$"
	cvc:    =~"^[0-9]{3,4}$"
}
`
	// Schema alone with empty items must succeed even with #CreditCard Luhn check.
	resp := callOverlay(t, OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"types.cue":          typesCue,
			"zz_dern_items.cue":  "package vault\nitems: {}\n",
		},
	})
	if resp.Error != nil {
		t.Fatalf("empty items with #CreditCard failed: %+v", resp.Error)
	}

	// Valid Luhn card succeeds, and _luhn is NOT exported.
	resp = callOverlay(t, OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"types.cue":          typesCue,
			"zz_dern_items.cue": `package vault
items: {
	"card": #CreditCard & {holder: "Alice", number: "4111 1111 1111 1111", expiry: "12/30", cvc: "123"}
}
`,
		},
	})
	if resp.Error != nil {
		t.Fatalf("valid #CreditCard failed: %+v", resp.Error)
	}
	if strings.Contains(string(*resp.Ok), "_luhn") {
		t.Fatalf("hidden _luhn field leaked into output: %s", string(*resp.Ok))
	}

	// Invalid Luhn card must fail.
	resp = callOverlay(t, OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"types.cue":          typesCue,
			"zz_dern_items.cue": `package vault
items: {
	"card": #CreditCard & {holder: "Alice", number: "4111 1111 1111 1112", expiry: "12/30", cvc: "123"}
}
`,
		},
	})
	if resp.Error == nil {
		t.Fatal("invalid Luhn #CreditCard unexpectedly succeeded")
	}

	// Missing required password on #Login must either fail directly or return null for first_incomplete.
	resp = callOverlay(t, OverlayEvalRequest{
		PackageName: "vault",
		Files: map[string]string{
			"cue.mod/module.cue": "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n",
			"types.cue":          typesCue,
			"zz_dern_items.cue": `package vault
items: {
	"login": #Login & {username: "alice"}
}
`,
		},
	})
	if resp.Error == nil {
		var out OverlayResult
		_ = json.Unmarshal(*resp.Ok, &out)
		if !strings.Contains(string(out.Instances["."]), `"password":null`) {
			t.Fatalf("missing password neither failed nor emitted null: %s", string(out.Instances["."]))
		}
	}
}
