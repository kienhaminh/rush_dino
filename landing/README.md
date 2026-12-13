# RushDino landing site

This Next.js project uses Bun 1.4.2 or newer and is independent of the Rust workspace. From `landing/`:

```sh
bun install --frozen-lockfile
bun run dev
```

Open [localhost:3000](http://localhost:3000). Before shipping changes, run `bun run lint` and `bun run build`; `bun run start` serves the production build.

- Main page: `app/page.tsx`; shared styles: `app/globals.css`.
- Follow `crates/desktop/src/theme.rs` tokens, [design rules](../DESIGN_RULES.md), and [contributor instructions](../AGENTS.md).

## Visual checks

With the site running on port 3000, run `node scripts/landing-shots.mjs http://localhost:3000` from the repository root using Node 22+ and Chrome. Set `CHROME` to override the default macOS executable. The script saves both themes across five viewport sizes in `dist/brand-shots/`.

After editing the Pocket Rex artwork, run `python3 scripts/mascot-avatar.py` from the repository root to regenerate the SVG, Lottie animation and character description in `assets/mascot/`.
