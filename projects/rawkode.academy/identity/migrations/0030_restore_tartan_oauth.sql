-- Tartan is back as the forge at code.rawkode.academy (0021 removed the
-- earlier spike's client). Public PKCE client, configured as a trusted client
-- in src/lib/auth.ts; this row keeps token FKs valid.
INSERT INTO oauth_application (id, name, client_id, client_secret, redirect_urls, type, disabled, created_at, updated_at)
VALUES (
  'tartan',
  'Tartan',
  'tartan',
  'pkce-public-client-placeholder',
  '["https://code.rawkode.academy/-/auth/oidc/callback","http://localhost:4321/-/auth/oidc/callback","http://127.0.0.1:4321/-/auth/oidc/callback"]',
  'public',
  0,
  unixepoch() * 1000,
  unixepoch() * 1000
)
ON CONFLICT(client_id) DO UPDATE SET
  redirect_urls = excluded.redirect_urls,
  disabled = 0,
  updated_at = excluded.updated_at;
