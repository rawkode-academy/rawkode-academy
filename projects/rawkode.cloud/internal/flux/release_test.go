package flux

import (
	"os"
	"os/exec"
	"strings"
	"testing"

	"gopkg.in/yaml.v3"
)

// Only execute the read-only release check, never the publisher or a dispatch.
func TestManualRelease(t *testing.T) {
	data, err := os.ReadFile("../../../../.github/workflows/rawkode-cloud.yml")
	if err != nil {
		t.Fatal(err)
	}
	var wf struct {
		On struct {
			Dispatch struct {
				Inputs map[string]struct {
					Type    string
					Default bool
				}
			} `yaml:"workflow_dispatch"`
		}
		Jobs map[string]struct {
			If, Needs   string
			Permissions map[string]string
			Steps       []struct{ Name, Run, If string }
		}
	}
	if err := yaml.Unmarshal(data, &wf); err != nil {
		t.Fatal(err)
	}
	input := wf.On.Dispatch.Inputs["publish"]
	job := wf.Jobs["publish"]
	if input.Type != "boolean" || input.Default || job.Needs != "validate" ||
		job.If != "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && inputs.publish == true && inputs.reviewed_sha == github.sha && github.run_attempt == '1'" {
		t.Fatal("publication must be explicit, first-attempt only and tied to reviewed main")
	}
	var gate string
	for name, job := range wf.Jobs {
		if name != "publish" && job.Permissions["packages"] == "write" {
			t.Fatal("unexpected package write access")
		}
		for _, step := range job.Steps {
			if step.Name == "Verify release request" && name == "validate" && step.If == "github.event_name == 'workflow_dispatch' && inputs.publish" {
				gate = step.Run
			}
			if strings.Contains(step.Run, "tag artifact") {
				t.Fatal("unexpected mutable release alias")
			}
		}
	}
	if gate == "" {
		t.Fatal("missing release preflight")
	}
	out, err := exec.Command("git", "rev-parse", "HEAD").Output()
	if err != nil {
		t.Fatal(err)
	}
	head := strings.TrimSpace(string(out))
	const main = "refs/heads/main"
	const dispatch = "workflow_dispatch"
	other := strings.Repeat("b", 40)
	for _, v := range []struct {
		event, ref, sha, reviewed, attempt string
		ok                                 bool
	}{
		{dispatch, main, head, head, "1", true},
		{"push", main, head, head, "1", false},
		{"pull_request", main, head, head, "1", false},
		{dispatch, "refs/heads/other", head, head, "1", false},
		{dispatch, main, head, head, "2", false},
		{dispatch, main, head, "", "1", false},
		{dispatch, main, head, head[:8], "1", false},
		{dispatch, main, head, other, "1", false},
		{dispatch, main, other, other, "1", false},
	} {
		cmd := exec.Command("bash", "-c", gate)
		cmd.Env = []string{"PATH=" + os.Getenv("PATH"), "GITHUB_EVENT_NAME=" + v.event, "GITHUB_REF=" + v.ref,
			"GITHUB_SHA=" + v.sha, "REVIEWED_SHA=" + v.reviewed, "GITHUB_RUN_ATTEMPT=" + v.attempt}
		if (cmd.Run() == nil) != v.ok {
			t.Fatalf("unexpected dispatch result %+v", v)
		}
	}
}
