## 1. The Worker

- [ ] 1.1 `projects/rawkode.tools/search-console`: `env.cue`, flake, `wrangler.jsonc` with no route and `workers_dev` off, a `SearchConsole` `WorkerEntrypoint` with `sites` and `query`
- [ ] 1.2 Service account JWT signing with Web Crypto, token cache, and the exchange at Google
- [ ] 1.3 Errors that name the cause (not configured, permission denied, property not found, quota, Google down) and never include the key, a token or a response body
- [ ] 1.4 Tests with Google mocked: token reuse and expiry, paging, filters, every error, no secret in any output
- [ ] 1.5 Deploy from CI on main with the secret from Infisical, and a check pipeline on pull requests

## 2. The module

- [ ] 2.1 `seo:read` module in `rawkode-tools-mcp`, operator audience, read-only, with the service binding
- [ ] 2.2 Tool descriptions that state the top-rows, Pacific Time, `final` and position caveats
- [ ] 2.3 Miniflare tests: no sign-in is refused, a guest sees no tools, an operator sees both
- [ ] 2.4 Update README.md for the module, scope and Worker

## 3. Prove it

- [ ] 3.1 After David's setup: `search_console_sites` lists the property
- [ ] 3.2 A 28-day query by page, and by page and query
- [ ] 3.3 Clicks and impressions for one page match the Search Console interface for the same finalised dates
- [ ] 3.4 Run `cuenv task check` and `cuenv task test` in both projects
