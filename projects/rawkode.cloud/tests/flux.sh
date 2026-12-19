# Exercise the exact predicate used before ESO credentials, success and access.
(
  digest=sha256:$(printf 'b%.0s' {1..64})
  url=$(cue export ./model -e production.gitops --out text)
  jq -n --arg url "$url" --arg digest "$digest" '
    def resource($k;$name):{kind:$k,metadata:{name:$name,namespace:"flux-system",generation:2},
      status:{observedGeneration:2,conditions:[{type:"Ready",status:"True",observedGeneration:2}]}};
    [(resource("OCIRepository";"bootstrap") | .spec={url:$url,ref:{digest:$digest}} | .status.artifact.revision=$digest),
     (resource("Kustomization";"bootstrap") | .spec={path:"./",sourceRef:{name:"bootstrap",kind:"OCIRepository"}} |
      .status.lastAppliedRevision=$digest),
     resource("HelmRelease";"external-secrets")]' >"$lab/flux"
  healthy() {
    jq -c "$1 | .[]" "$lab/flux" | jq -se --arg digest "$digest" --arg url "$url" -f ops/flux-health.jq >/dev/null
  }
  healthy '.'
  for mutation in '.[0].metadata.generation+=1' '.[1].status.observedGeneration=1' '.[2].status.conditions[0].observedGeneration=1' \
      '.[0].spec.ref.digest="sha256:wrong"' '.[0].status.artifact.revision="stale"' '.[1].status.lastAppliedRevision="old"' \
      '.[1].spec.sourceRef.name="other"' '.[0].spec.url="oci://other"'; do
    reject healthy "$mutation"
  done
  echo 'Flux rejects stale generation, source, artifact and applied revision'
)
