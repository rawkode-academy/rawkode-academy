-- Tartan moves to code.rawkode.dev. The old callback stays until
-- code.rawkode.academy only redirects. Matches src/lib/auth.ts.
UPDATE oauth_application SET
  redirect_urls = '["https://code.rawkode.dev/-/auth/oidc/callback","https://code.rawkode.academy/-/auth/oidc/callback","http://localhost:4321/-/auth/oidc/callback","http://127.0.0.1:4321/-/auth/oidc/callback"]',
  updated_at = unixepoch() * 1000
WHERE client_id = 'tartan';
