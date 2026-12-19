# Input order is fixed by flux_health. Each controller must have observed its
# current spec. Ready alone can still describe the previous artifact.
def current($kind; $name):
  .kind==$kind and .metadata.name==$name and .metadata.namespace=="flux-system" and
  (.metadata.generation | type=="number" and .>=1) and
  .status.observedGeneration==.metadata.generation and
  (.metadata.generation as $g |
    [.status.conditions[] | select(.type=="Ready")] |
    length==1 and .[0].status=="True" and .[0].observedGeneration==$g);
.[0] as $source | .[1] as $deployment | .[2] as $release |
$source.status.artifact.revision as $revision |
length==3 and ($digest|test("^sha256:[0-9a-f]{64}$")) and
($source | current("OCIRepository";"bootstrap") and .spec.url==$url and
  .spec.ref=={digest:$digest} and
  ($revision==$digest or ($revision|test("^[A-Za-z0-9_.-]+@"+$digest+"$")))) and
($deployment | current("Kustomization";"bootstrap") and .spec.path=="./" and
  .spec.sourceRef.kind=="OCIRepository" and .spec.sourceRef.name=="bootstrap" and
  (.spec.sourceRef.namespace // "flux-system")=="flux-system" and
  .status.lastAppliedRevision==$revision) and
($release | current("HelmRelease";"external-secrets"))
