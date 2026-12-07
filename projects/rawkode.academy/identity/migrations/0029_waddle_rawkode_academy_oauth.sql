-- Waddle tenant rawkode.academy: the server at xmpp.rawkode.academy signs
-- users in as client waddle-rawkode-academy (public PKCE client).
INSERT INTO oauth_application (id, name, client_id, client_secret, redirect_urls, type, disabled, created_at, updated_at)
VALUES (
  'waddle-rawkode-academy',
  'Rawkode Academy Chat',
  'waddle-rawkode-academy',
  'pkce-public-client-placeholder',
  '["https://xmpp.rawkode.academy/api/auth/callback"]',
  'public',
  0,
  unixepoch() * 1000,
  unixepoch() * 1000
)
ON CONFLICT(client_id) DO NOTHING;
