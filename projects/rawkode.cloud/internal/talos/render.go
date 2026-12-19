package talos

import (
	"bytes"
	"fmt"
	"io"
	"strings"

	"gopkg.in/yaml.v3"
)

// RenderNode applies legacy machine edits to the v1alpha1 document only.
// Talos 1.12+ also emits a HostnameConfig and other separate documents.
// yaml.Unmarshal on the whole stream silently discards them.
func RenderNode(input []byte, name string, sans []string, controlPlane, mayastor bool, privateIP string) ([]byte, error) {
	var docs []map[string]any
	var machine map[string]any
	var hostname map[string]any
	decoder := yaml.NewDecoder(bytes.NewReader(input))
	for {
		var d map[string]any
		err := decoder.Decode(&d)
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("decode Talos document: %w", err)
		}
		if len(d) == 0 {
			continue
		}
		switch {
		case d["machine"] != nil:
			if machine != nil {
				return nil, fmt.Errorf("duplicate machine document")
			}
			machine = d
		case d["kind"] == "HostnameConfig":
			hostname = d
		case d["kind"] == "KubeAPIServerConfig" && privateIP != "":
			return nil, fmt.Errorf("private management needs a Talos 1.13 machine contract")
		}
		docs = append(docs, d)
	}
	if machine == nil {
		return nil, fmt.Errorf("Talos machine document missing")
	}
	raw, err := yaml.Marshal(machine)
	if err != nil {
		return nil, err
	}
	raw, err = WithNodeName(raw, name)
	if err != nil {
		return nil, err
	}
	raw, err = WithCertSANs(raw, sans...)
	if err != nil {
		return nil, err
	}
	if mayastor {
		raw, err = WithMayastorNode(raw)
		if err != nil {
			return nil, err
		}
		if controlPlane {
			raw, err = WithMayastorControlPlane(raw)
			if err != nil {
				return nil, err
			}
		}
	}
	clear(machine)
	if err := yaml.Unmarshal(raw, &machine); err != nil {
		return nil, err
	}
	if hostname != nil {
		delete(hostname, "auto")
		hostname["hostname"] = name
		network := ensureMapField(ensureMapField(machine, "machine"), "network")
		delete(network, "hostname")
		if len(network) == 0 {
			delete(ensureMapField(machine, "machine"), "network")
		}
	}
	if privateIP != "" {
		subnets := []string{privateIP + "/32"}
		kubelet := ensureMapField(ensureMapField(machine, "machine"), "kubelet")
		ensureMapField(kubelet, "nodeIP")["validSubnets"] = subnets
		if controlPlane {
			ensureMapField(ensureMapField(machine, "cluster"), "etcd")["advertisedSubnets"] = subnets
		}
	}
	if controlPlane && privateIP != "" {
		api := ensureMapField(ensureMapField(machine, "cluster"), "apiServer")
		api["certSANs"] = normalizeStringSet(append(stringSlice(api["certSANs"]), sans...)...)
		args := ensureMapField(api, "extraArgs")
		for key := range args {
			if strings.HasPrefix(key, "oidc-") || key == "authentication-config" {
				return nil, fmt.Errorf("conflicting authentication option %s", key)
			}
		}

	}
	var out bytes.Buffer
	enc := yaml.NewEncoder(&out)
	enc.SetIndent(2)
	for _, d := range docs {
		if err := enc.Encode(d); err != nil {
			return nil, err
		}
	}
	if err := enc.Close(); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}
