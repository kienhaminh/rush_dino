# RushDino landing site

This Next.js project uses Bun 1.4.2 or newer and is independent of the Rust workspace. From `landing/`:

```sh
bun install --frozen-lockfile
bun run dev
```

Open [localhost:3000](http://localhost:3000). Before shipping changes, run `bun run lint` and `bun run build`; `bun run start` serves the production build.

- Main page: `app/page.tsx`; shared styles: `app/globals.css`.
- Follow [the design system](../docs/design.md), especially §6 Marketing surfaces.
- Capture screenshots from the repository root with `bun scripts/landing-shots.mjs [url]`; the URL defaults to `http://localhost:3107`, the `.claude/launch.json` port, so pass `http://localhost:3000` for `bun run dev`.
- Follow [contributor instructions](../AGENTS.md), including the same-task design mock update for UI changes.
