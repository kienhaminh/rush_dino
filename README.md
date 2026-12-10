# RushDino's public pages

GitHub Pages serves this folder at `https://kienhaminh.github.io/rush_dino/` from the `gh-pages` branch.

- `oauth/client.json` is RushDino's OAuth client ID metadata document (CIMD). Its URL is the `client_id` RushDino signs in to MCP connectors with wherever the authorization server takes one (Vercel, Railway), so nothing is registered per sign-in. `client_id` must stay equal to the URL it is served at, and to `CLIENT_METADATA_URL` in `crates/server/src/mcp_manager/oauth.rs`. The redirect is the desktop's loopback listener: `127.0.0.1` on any port, path `/callback`.
- `oauth/logo.png` is the mark consent screens show (PNG under 100 KB).
- `.nojekyll` serves the files as they are.

Publish a change after it lands on `dev`:

```sh
git push origin "$(git subtree split --prefix deploy/pages origin/dev)":refs/heads/gh-pages
```
