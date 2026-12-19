-- Keep OAuth token foreign keys valid for the dedicated kubectl audience.
-- The public client authenticates with S256 PKCE, never a distributed secret.
INSERT INTO oauth_application (id, name, client_id, client_secret, redirect_urls, type, disabled, created_at, updated_at)
VALUES (
  'rawkode-cloud-kubectl',
  'Rawkode Cloud kubectl',
  'rawkode-cloud-kubectl',
  'pkce-public-client-placeholder',
  '["http://127.0.0.1:18000/"]',
  'public',
  0,
  unixepoch() * 1000,
  unixepoch() * 1000
)
ON CONFLICT(client_id) DO NOTHING;
