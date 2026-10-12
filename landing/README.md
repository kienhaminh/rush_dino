# RushDino landing site

This Next.js project uses Bun 1.4.2 or newer and is independent of the Rust workspace. From `landing/`:

```sh
bun install --frozen-lockfile
bun run dev
```

Open [localhost:3000](http://localhost:3000). Before shipping changes, run `bun run lint` and `bun run build`; `bun run start` serves the production build.

- Main page: `app/page.tsx`; shared styles: `app/globals.css`.
- Fonts: Bricolage Grotesque for marketing headings, Inter for body text, and JetBrains Mono for machine text, configured in `app/layout.tsx`.
- Follow the [brand guide](../docs/brand/BRAND.md), especially marketing surfaces. CSS values mirror [brand tokens](../docs/brand/tokens.json).
- Capture screenshots from the repository root with `bun scripts/landing-shots.mjs`.
- Follow [contributor instructions](../AGENTS.md), including the same-task design mock update for UI changes.
