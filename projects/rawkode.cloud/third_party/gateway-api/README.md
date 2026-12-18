# Kubernetes Gateway API

The [v1.4.1 experimental manifest](https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.4.1/experimental-install.yaml) from the Kubernetes Authors is distributed unmodified under [Apache 2.0](LICENSE) and compressed with `gzip -n -9`. The SHA-256 of the decompressed file is `553327e0ff32a1a2be446bf93823c8413cf9253ac6a6d5407eebd1e8d269f69e`.

The provider verifies the checksum and all 12 bundle version annotations before invoking kubectl. To reproduce the file from this directory in a trusted review checkout, run

```sh
curl -q --proto '=https' --proto-redir '=https' -fsSL --connect-timeout 10 --max-time 120 \
  https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.4.1/experimental-install.yaml -o upstream.yaml
echo '553327e0ff32a1a2be446bf93823c8413cf9253ac6a6d5407eebd1e8d269f69e  upstream.yaml' | sha256sum -c - &&
  gzip -n -9c upstream.yaml | cmp - v1.4.1.yaml.gz
```

Review release, file, CRD count and digest together on any upgrade. Update `model/production.cue` and `lifecycle/graph.cue` in the same change.
