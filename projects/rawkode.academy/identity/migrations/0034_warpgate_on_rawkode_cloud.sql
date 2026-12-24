-- Warpgate is at rawkode.cloud, not access.rawkode.cloud. Matches src/lib/auth.ts, which is the
-- one that counts: this row stays disabled and without a secret.
UPDATE oauth_application SET
  redirect_urls = '["https://rawkode.cloud/@warpgate/api/sso/return"]',
  updated_at = unixepoch() * 1000
WHERE client_id = 'rawkode-cloud-warpgate';

-- Teleport's client, whose callback was on the same name. Teleport is gone.
UPDATE oauth_application SET
  disabled = 1,
  updated_at = unixepoch() * 1000
WHERE client_id = 'rawkode-cloud';
