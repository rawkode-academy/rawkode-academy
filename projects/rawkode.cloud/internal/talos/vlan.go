package talos

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"time"

	"gopkg.in/yaml.v3"
)

var uplinkPattern = regexp.MustCompile("^[a-z][a-z0-9]{0,9}$")
var schematicPattern = regexp.MustCompile("^[0-9a-f]{64}$")

func ValidUplink(name string) bool { return uplinkPattern.MatchString(name) }

func networkSchematic(base []byte, parent string, vlan uint32) ([]byte, error) {
	if !ValidUplink(parent) || vlan < 1 || vlan > 4094 {
		return nil, fmt.Errorf("invalid VLAN or uplink")
	}
	var spec map[string]any
	if err := yaml.Unmarshal(base, &spec); err != nil {
		return nil, err
	}
	custom, ok := spec["customization"].(map[string]any)
	if !ok || custom["extraKernelArgs"] != nil {
		return nil, fmt.Errorf("expected a base schematic without kernel overrides")
	}
	// Configure the parent explicitly to suppress its default DHCP operator
	// in maintenance. Only the private, tagged link should request DHCP.
	link := fmt.Sprintf("%s.%d", parent, vlan)
	custom["extraKernelArgs"] = []string{"ip=:::::" + parent + ":off", "vlan=" + link + ":" + parent, "ip=" + link + ":dhcp"}
	return yaml.Marshal(spec)
}

// Use only the existing public schematic, interface name and VLAN ID.
// Keep all credentials and machine configuration out of Image Factory.
func PrivateSchematic(ctx context.Context, base, parent string, vlan uint32) (string, error) {
	if !schematicPattern.MatchString(base) {
		return "", fmt.Errorf("invalid base schematic ID")
	}
	const factory = "https://factory.talos.dev/schematics"
	client := http.Client{Timeout: 30 * time.Second}
	request := func(method, url string, body io.Reader) ([]byte, error) {
		req, err := http.NewRequestWithContext(ctx, method, url, body)
		if err != nil {
			return nil, err
		}
		if body != nil {
			req.Header.Set("Content-Type", "application/yaml")
		}
		resp, err := client.Do(req)
		if err != nil {
			return nil, err
		}
		defer resp.Body.Close()
		if resp.StatusCode < 200 || resp.StatusCode >= 300 {
			return nil, fmt.Errorf("Image Factory: %s", resp.Status)
		}
		return io.ReadAll(io.LimitReader(resp.Body, 65536))
	}
	raw, err := request(http.MethodGet, factory+"/"+base, nil)
	if err != nil {
		return "", err
	}
	spec, err := networkSchematic(raw, parent, vlan)
	if err != nil {
		return "", err
	}
	result, err := request(http.MethodPost, factory, bytes.NewReader(spec))
	if err != nil {
		return "", err
	}
	var created struct{ ID string }
	if err := json.Unmarshal(result, &created); err != nil || !schematicPattern.MatchString(created.ID) {
		return "", fmt.Errorf("invalid Image Factory response")
	}
	return created.ID, nil
}

// Persist both links independently of the initial image's kernel arguments.
// The parent DHCP client supplies egress once the host firewall is configured.
func WithPrivateNetwork(config []byte, parent string, vlan uint32) ([]byte, error) {
	if !ValidUplink(parent) || vlan < 1 || vlan > 4094 {
		return nil, fmt.Errorf("invalid VLAN or uplink")
	}
	link := fmt.Sprintf("%s.%d", parent, vlan)
	return append(config, fmt.Sprintf(`
---
apiVersion: v1alpha1
kind: LinkConfig
name: %[1]s
up: true
---
apiVersion: v1alpha1
kind: VLANConfig
name: %[2]s
parent: %[1]s
vlanID: %[3]d
---
apiVersion: v1alpha1
kind: DHCPv4Config
name: %[1]s
ignoreHostname: true
---
apiVersion: v1alpha1
kind: DHCPv4Config
name: %[2]s
ignoreHostname: true
routeMetric: 2048
`, parent, link, vlan)...), nil
}
