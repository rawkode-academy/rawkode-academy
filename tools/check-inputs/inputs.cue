// Input patterns shared by the repository's checks.
package check_inputs

// Every file except Markdown and OpenSpec's change manifests: `"src/\(#Code)"` in place of
// `src/**`. Such files are documents here, no check reads them, and a push that changes only them
// should not run one. MDX stays an input, because it holds components.
//
// cuenv's inputs can't leave files out, so this spells out every ending but `.md` and
// `openspec.yaml`, one letter further each time. Its `*` also matches `/`.
#Code: "{" +
	"*[!dl],*[!m]d,*[!.]md," +
	"*[!m]l,*[!a]ml,*[!y]aml,*[!.]yaml,*[!c].yaml,*[!e]c.yaml,*[!p]ec.yaml,*[!s]pec.yaml,*[!n]spec.yaml,*[!e]nspec.yaml,*[!p]enspec.yaml,*[!o]penspec.yaml," +
	// `[!x]` needs a character, so a name that is only the end of one of those two is written out.
	"md,d,penspec.yaml,enspec.yaml,nspec.yaml,spec.yaml,pec.yaml,ec.yaml,c.yaml,.yaml,yaml,aml,ml,l" +
	"}"

// What `cuenv sync -A` reads besides cue.mod and cuenv.lock, as module paths: the CUE of every
// project and the files that some of it embeds. A task that runs it depends on all of them, since
// one broken project fails the sync.
#EveryProject: [
	"**/*.cue",
	"infrastructure/*/kubernetes-ca.crt",
	"projects/rawkode.tools/observability-collector/basin/*.sql",
	"projects/rawkode.cloud/{kubeconfig.yaml,manifests/cilium.yaml,manifests/flux-sync.yaml}",
]

// What `bun install --frozen-lockfile` reads, as module paths, also with a filter: it compares every
// package.json with bun.lock, which names the patches and not what is in them.
#Install: ["**/package.json", "bun.lock", "projects/rawkode.dev/patches/**"]
