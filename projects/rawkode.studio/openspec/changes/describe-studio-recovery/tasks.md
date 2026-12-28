## 1. Verify the baseline

- [x] 1.1 Check the takeover query, stale-owner SQL tests and integrity labels against the current publishing and recording specs. Trace the separate guest change through the session routes, provider failure cases and private chat selection tests.

- [ ] 1.2 Review the scenarios against the pinned sources before promoting them to current specifications.

## 2. Check Studio documentation and tooling

- [x] 2.1 Compare `README.md` and `docs/platform-capabilities.md` with current behaviour. No producer behaviour changes in this change. Compare the verifier’s migration list and distinguish new redemptions from returning guests.
- [ ] 2.2 Update `README.md` and `docs/` if the review changes the documented recovery instructions.
- [x] 2.3 Run `cuenv task check` and `cuenv task test` with Cuenv 0.94.0 and Nix 2.28.3 after installing the root and Studio dependencies. Astro checked 132 files with no errors, no warnings and two hints. All 566 tests passed in 47 files on `e6def259bb91eaa4e998b9cc7bec81f6ce72610a`. The Studio tree is unchanged at the design revision.
