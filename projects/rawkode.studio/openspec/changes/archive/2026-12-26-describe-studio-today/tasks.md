## 1. Correct the stale documents

- [x] 1.1 `README.md`: Studio's main pipeline applies migrations and deploys; only pull requests are validation-only
- [x] 1.2 `docs/platform-capabilities.md`: invites expire; revoking one is what is missing

## 2. Make these the current specifications

- [x] 2.1 Archive this change, so the ten capabilities move to `openspec/specs`
- [x] 2.2 Link `openspec/specs` from `README.md`
- [x] 2.3 Run `cuenv task check` and `cuenv task test`
