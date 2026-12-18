# No registry provider, credentials or network API. Exercise Cuenv recovery
# when a provider allocates an object but never returns the resulting ID.
sed -i '/^  providers:_graph.providers/d; /^  resources:_graph.resources/d' env.cue
cat >>env.cue <<'CUE'
infrastructure: {
  providers: scaleway:{source:"test/scaleway", path:".tmp/orderfixture"}
  resources:cp01:{
    type:"scaleway_baremetal_server"
    configuration:{
      project_id:"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
      name:"lab-cp01"
      zone:"fr-par-1"
      offer:"33333333-3333-3333-3333-333333333333"
      protected:true
      install_config_afterward:true
    }
  }
}
CUE
order_test() {
  jq -e '.data.summary.create==1' result >/dev/null
  if apply >refusal 2>&1; then exit 1; fi
  grep -q 'simulated loss of acknowledgement' refusal
  plan
  jq -e '.data.summary.create==1' result >/dev/null
  # A create plan alone cannot prove absence. Resolve an exact match first.
  target=$(cue export . -e infrastructure.resources.cp01.configuration)
  id=$(jq -er --argjson expected "$target" 'select(del(.id)==$expected) | .id' .tmp/allocation.json)
  if infra import scaleway_baremetal_server.cp01 wrong-id >refusal 2>&1; then exit 1; fi
  infra import scaleway_baremetal_server.cp01 "$id"
  plan
  jq -e '.data.summary.unchanged==1' result >/dev/null
  apply
  [[ $(wc -l <.tmp/orders) == 1 ]]
  echo "Imported stable mock provider ID, one allocation"
}
