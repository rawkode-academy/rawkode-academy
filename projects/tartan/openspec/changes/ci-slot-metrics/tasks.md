## 1. Forge

- [ ] 1.1 `tartan.ci.slots.at_grant` with boundaries 1 to 16, recorded after the grant's transaction and only for a new grant
- [ ] 1.2 `tartan.ci.slots.limit`, recorded when a slot is asked for and when the admissions change
- [ ] 1.3 Remove `tartan.ci.slots.in_use`
- [ ] 1.4 Tests: three grants and releases between two exports, a renewal, each refusal, more than 16 slots

## 2. Deployment

- [ ] 2.1 `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta` in `gitops/kustomization.yaml`
- [ ] 2.2 Test the exporter with the setting: histograms have a minimum and maximum, `http.server.active_requests` stays a total

## 3. Docs and checks

- [ ] 3.1 Update Observability in the docs: both metrics, the setting, and that the limit has no reading while nothing asks
- [ ] 3.2 Run `scripts/e2e.sh`
- [ ] 3.3 After the release, check the three points of the rollout in Basin, and note the first day with data in issue 4
