-- Reserve token/consent foreign keys only. Better Auth checks trustedClients
-- first. Keep the database fallback disabled and incapable of authenticating.
INSERT INTO oauth_application (id, name, client_id, client_secret, redirect_urls, type, disabled, created_at, updated_at)
VALUES (
  'rawkode-cloud-warpgate',
  'Rawkode Cloud Warpgate',
  'rawkode-cloud-warpgate',
  NULL,
  '["https://access.rawkode.cloud/@warpgate/api/sso/return"]',
  'web',
  1,
  unixepoch() * 1000,
  unixepoch() * 1000
)
ON CONFLICT(client_id) DO NOTHING;

-- Clear the previous placeholder on installations that already ran 0031.
UPDATE oauth_application SET client_secret = NULL
WHERE client_id = 'rawkode-cloud-kubectl' AND type = 'public';
