# Evaluate the full, unmodified provider graph. Rewrite only import paths so
# that the temporary inventory cannot be unified with an operator's checkout.
(
  dst="$lab/live"
  mkdir -p "$dst/infrastructure/rawkode-cloud" "$dst/projects/rawkode.cloud"
  cp "$infra"/{env,infrastructure,production,gate}.cue "$dst/infrastructure/rawkode-cloud/"
  cp -r model render lifecycle "$dst/projects/rawkode.cloud/"
  rm -f "$dst/projects/rawkode.cloud"/{model/site,render/approved}.cue
  cd "$dst"
  sed -i "s|rawkode-academy/rawkode-academy/projects/|rawkode-academy/rawkode-academy/${lab##*/}/live/projects/|g" \
    infrastructure/rawkode-cloud/*.cue projects/rawkode.cloud/render/*.cue
  cd infrastructure/rawkode-cloud
  printf 'package cuenv\n_orders:{}\n' >orders.cue
  cue export . -e infrastructure | jq -e '(.resources|length)==8' >/dev/null
  sed -n '/^package cloud$/,/^}$/p' "$OLDPWD/../../projects/rawkode.cloud/tests/production.sh" >"$lab/site"
  site=../../projects/rawkode.cloud/model/site.cue
  cp "$lab/site" "$site"
  cue export . -e env | jq -e '
    .SCW_DEFAULT_ORGANIZATION_ID.value=="66666666-6666-6666-6666-666666666666" and
    .SCW_DEFAULT_PROJECT_ID.value=="6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436"
  ' >/dev/null
  cue export . -e infrastructure | jq -e '
    .providerEnvironment=="isolated" and .state.s3.bucket=="cuenv-state" and
    (.resources|length)==25 and
    ([.resources[]|select((.type|startswith("cloud_"))|not)] | length==8 and all(.[]; .dependsOn==["preflight"])) and .resources.warpgate.dependsOn==["platform"] and
    .resources.platform.dependsOn==["cilium","eso_login"] and
    .resources.platform.configuration.revision==.resources.warpgate.configuration.platform_revision and
    ([.resources[]|select(.type=="cloud_order")]|length)==3 and
    .resources.cp01.configuration.network_id.cuenvOutput.name=="private" and
    .resources.cp02.configuration.ipam_id.cuenvOutput.name=="address_cp02" and
    .resources.install_cp01.configuration.server_id.cuenvOutput.name=="cp01" and
    .resources.warpgate.configuration.gateway_ip=="10.77.0.21"
  ' >/dev/null
  revision=$(cue export . -e infrastructure.resources.platform.configuration.revision --out text)
  sed 's/credentialGeneration:1/credentialGeneration:2/' "$lab/site" >"$site"
  [[ $(cue export . -e infrastructure.resources.warpgate.configuration.platform_revision --out text) != "$revision" ]]
  for change in '/maxSetupCents:/d' '/maxMonthlyCents:/d' 's/one_month/one_year/' '/organizationID:/d' '/buy:/d' '/isolation:/d' '/gatewaySSHKey:/d' 's/10.77.0.21/10.77.0.11/' 's/10.77.0.22/10.77.0.21/'; do
    sed "$change" "$lab/site" >"$site"
    reject cue export . -e '[infrastructure,env]'
  done
  echo 'Checked 25 production resources and explicit billing, network and gateway identity gates.'
)
