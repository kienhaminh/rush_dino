# RushDino's public pages

GitHub Pages serves the two public OAuth files at `https://kienhaminh.github.io/rush_dino/oauth/`.

- `oauth/client.json` is RushDino's OAuth client ID metadata document (CIMD). Its URL is the `client_id` RushDino signs in to MCP connectors with wherever the authorization server takes one (Vercel, Railway), so nothing is registered per sign-in. `client_id` must stay equal to the URL it is served at, and to `CLIENT_METADATA_URL` in `crates/server/src/mcp_manager/oauth.rs`. The redirect is the desktop's loopback listener: `127.0.0.1` on any port, path `/callback`.
- `oauth/logo.png` is the mark consent screens show (PNG under 100 KB).

Changes to `deploy/pages/oauth/` or the [Pages workflow](../../.github/workflows/pages.yml) on
`dev` publish automatically. Keep GitHub Pages set to **GitHub Actions** and allow only
`dev` to deploy to the `github-pages` environment. After a deployment, check the
[client document](https://kienhaminh.github.io/rush_dino/oauth/client.json) and
[logo](https://kienhaminh.github.io/rush_dino/oauth/logo.png) at their original URLs.
