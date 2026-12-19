package talos

import (
	"os/exec"
	"strings"
	"testing"
)

func TestPrivatePivot(t *testing.T) {
	base := []byte(installerSpec)
	if strings.Contains(strings.ToLower(installerSpec), "netbird") {
		t.Fatal("unexpected overlay extension")
	}
	result, err := networkSchematic(base, "eno1", 132)
	if err != nil {
		t.Fatal(err)
	}
	for _, part := range []string{"siderolabs/nvme-cli", "ip=:::::eno1:off", "vlan=eno1.132:eno1", "ip=eno1.132:dhcp"} {
		if !strings.Contains(string(result), part) {
			t.Fatal("missing", part)
		}
	}
	if _, err := networkSchematic(base, "eno1", 0); err == nil {
		t.Fatal("invalid tag accepted")
	}
	if _, err := networkSchematic(result, "eno1", 42); err == nil {
		t.Fatal("conflicting settings accepted")
	}
	script := BuildPivotScript(PivotParams{PrivateUplink: "eno1"})
	check := strings.Index(script, "/sys/class/net/eno1/device")
	if check < 0 || check > strings.Index(script, "wipefs") {
		t.Fatal("missing pre-wipe check")
	}
	cmd := exec.Command("bash", "-n")
	cmd.Stdin = strings.NewReader(script)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatal(string(out), err)
	}
}
