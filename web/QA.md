# Local web acceptance

Operator and channel delivery owns the browser adapter. Existing Rust/Swift proofs cover runtime persistence and policies; they cannot detect browser request signing, DOM rendering, route races, or browser-only CSRF.

| Contract / credible regression                                                  | Primary proof                                                    | Decision and distinct value                                                           | Evidence                                  |
| ------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ----------------------------------------- |
| Local gateway preserves authenticated request bytes, query and upstream errors  | `server.test.mjs` actual HTTP tests                              | Add before implementation: browser cannot attach desktop HMAC or keep operator secret | `npm --prefix web test`                   |
| Untrusted websites cannot use the signed gateway                                | `server.test.mjs` origin/host/path cases                         | Add before implementation: gateway is a new credential boundary                       | `npm --prefix web test`                   |
| Chat submit, reload, cancel and question delivery use durable runs              | browser smoke with real Rust server and controlled LLM transport | New browser composition; no replacement runtime implementation                        | Replay procedure in README; results below |
| Project and Agent edits and settings persist through browser reload             | browser smoke with real Rust server                              | New browser forms and serialization                                                   | Replay procedure in README; results below |
| Native layout, light/dark, empty states and narrow screens remain usable       | browser inspection and captured screenshots                      | Manual UI proof; no source-string assertions                                          | Results below                             |

The UI follows `docs/design/mock.html` and native brand tokens. Initial scope: Chat, Projects, Agents, Settings. Native-only lifecycle and dictation, Telegram, Workflows and other workspace sections remain outside this version.

## Verified result

- `npm run lint`, `npm run build`, `npm run format:check`: passed (strict TypeScript, ESLint React rules, Vite production bundle).
- Gateway real HTTP suite: 8 cases passed under Node 22.16.0; static confinement, fresh HMAC byte/query preservation and auth-header replacement, Host/Origin/Fetch-Site refusal, 2 MiB limit, disconnect cancellation, development origin, and loopback-only upstream admission.
- Production browser proof: `python3 web/scripts/smoke.py`, passed all 8 contracts. Evidence: `dist/web-smoke/20261006-170356/results.json`, browser screenshots and Rust/gateway/LLM logs. All homes are disposable; no real operator home or credentials used.
- Vite development browser proof: `python3 web/scripts/smoke.py --dev`, passed all 8 contracts. Final UI evidence, including the existing app icon: `dist/web-smoke/20261006-170938/results.json` and screenshots. One screenshot capture required the bounded Chrome timeout retry; behavioral assertions passed unchanged.
- Workspace `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`: passed with `RUSTC_WRAPPER=` because sandboxed sccache returned EPERM. The test run required loopback permission; the server integration suite reports 198 passed and 2 ignored. No Rust changes belong to this web feature.
- Browser/IAB unavailable; Chrome connector returned `ERR_BLOCKED_BY_CLIENT` for loopback. The retained smoke script uses headless Chrome CDP, matching the existing repository screenshot approach.

## Visual inspection

Reference: `docs/design/mock.html`, rendered to `native-design-reference.png`. Implementation inspected through `view_image` at 1180×780 and 390×844, including chat, Project detail, Agent files, Settings light/dark and mobile drawer.

| Comparison          | Evidence and decision                                                                                                                                          |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Palette             | Native chrome/canvas/surface/text/accent hex values reused; light and dark Settings screenshots remain neutral with one indigo action.                         |
| Layout              | 240px rail, 4px outer gutter and flush content panel match the desktop skeleton. Browser toolbar intentionally replaces native window controls.                |
| Typography          | Native system font family, 13px controls, larger page heading and readable 14px transcript; inspected Agent files and settings labels.                         |
| Containers          | Projects/Agents use rows and disclosures; Settings uses horizontal sections. No decorative dashboard tiles.                                                    |
| Identity            | Existing RushDino app icon reused; initial letter placeholder removed during visual review.                                                                    |
| Responsive behavior | 390px chat has no horizontal overflow; sidebar drawer closes after choosing a route. Composer and form controls remain usable.                                 |
| Copy                | Supported routes use Main, Projects, Agents, Settings; labels and form actions correspond to real endpoints. No invented metrics or sample data in shipped UI. |

Intentional first-version differences: HTTP Run polling instead of token streaming; text-only transcript rendering; four selected routes; generic Talk to Main shortcut; new OAuth pairing and explicit API-key deletion remain desktop/CLI flows. Existing configured OAuth profiles can be selected for chat.

LLM behavior was verified with a controlled transport against the real Rust runtime. Live provider credentials, provider verification requests, and the complete browser loading/error state matrix were not exercised.
