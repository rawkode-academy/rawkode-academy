# Exercise the actual production CUE composition in the temporary test module.
cp env.cue infrastructure.cue "$project/"
cp -r lifecycle "$project/"
# Resolve the synthetic sources in this copy only.
sed -i "s|/projects/rawkode.cloud/render\"|/${lab##*/}/projects/rawkode.cloud/render\"|" "$project/infrastructure.cue"
(
  cd "$project"
  {
    echo 'package cuenv'
    cat <<'CUE'
_commission:production:{
  isolation:"external-acl-confirmed"
  bootstrap:"initialize-empty-quorum"
  platformDigest:"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
  clusterCA:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  credentialGeneration:1
  enrollment:verified:{cp01:"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",cp02:"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA=",cp03:"CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCA="}
  for k in ["1","2","3"] {
    "cp0\(k)":{
      serverID:"00000000-0000-0000-0000-00000000000\(k)"
      serial:"DISPOSABLE-\(k)"
      approveWrite:"install-00000000-0000-0000-0000-00000000000\(k)-DISPOSABLE-\(k)"
      vlan:123
      imageSHA256:"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
      schematic:"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
    }
  }
}
CUE
  } >"$lab/admitted"
  cp "$lab/admitted" commission.cue
  mv render/fixture.cue "$lab/fixture.saved"
  reject cue export . -e infrastructure
  mv "$lab/fixture.saved" render/fixture.cue
  cue export . -e infrastructure | jq -e '
    .providerEnvironment=="isolated" and .providers.cloud.source=="rawkode/cloud" and
    (.resources|length)==10 and .resources.install_cp02.configuration.private_ip=="10.77.0.12" and
    (.resources.quorum.dependsOn|sort)==["machine_cp01","machine_cp02","machine_cp03"] and
    .resources.platform.dependsOn==["cilium"] and .resources.cilium.dependsOn==["gateway"] and
    .resources.gateway.dependsOn==["quorum"]' >/dev/null
  echo '_commission:production:enrollment:verified:cp03:"wrong"' >>commission.cue
  reject cue export . -e infrastructure
  sed 's/gatewayVersion: fleet.versions.gatewayAPI/gatewayVersion: "v1.0.0"/' infrastructure.cue >"$lab/bad-version"
  cp infrastructure.cue "$lab/original"
  cp "$lab/bad-version" infrastructure.cue
  cp "$lab/admitted" commission.cue
  reject cue export . -e infrastructure
  cp "$lab/original" infrastructure.cue
  sed '/enrollment:/d'  "$lab/admitted" >commission.cue
  cue export . -e infrastructure | jq -e '(.resources|length)==3 and all(.resources[];.type=="cloud_install")' >/dev/null
  for change in 's/B/A/g' 's/AAAA/%/' '/isolation:/d' '/bootstrap:/d' '/approveWrite:/d' 's/install-/wrong-/' \
    's/vlan:123/vlan:0/' 's/,"3"//' 's/credentialGeneration:1/credentialGeneration:0/'; do
    sed "$change" "$lab/admitted" >commission.cue
    reject cue export . -e infrastructure
  done
)
echo "Checked all ten resource declarations, dependencies and refusal gates."
