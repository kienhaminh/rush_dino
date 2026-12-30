# RushDino landing site

This Next.js project uses Bun 1.4.2 or newer and is independent of the Rust workspace. From `landing/`:

```sh
bun install --frozen-lockfile
bun run dev
```

Open [localhost:3000](http://localhost:3000). Before shipping changes, run `bun run lint` and `bun run build`; `bun run start` serves the production build.

- Main page: `app/page.tsx`; shared styles: `app/globals.css`.
- Follow `crates/desktop/src/theme/` tokens, [design rules](../DESIGN_RULES.md), and [contributor instructions](../AGENTS.md).
- The page follows What, Why, How: `hero` says what RushDino is (self-hosted AI bots on your own subscription) with one picture of app, server and plan; `why` holds the three reasons (self-hosted, your subscription, flexible); `features` shows Channels, Spaces and Dreaming in large rows, then four smaller capabilities; `how` is the three steps with the install command; `closing` has the dark closing band and the footer. All live in `components/site/`.
- Motion is CSS only (`app/globals.css`). `effects.tsx` adds the two browser hooks: `data-reveal` fades an element up when it scrolls into view, and `.spotlight` cards follow the pointer. Every animation stops under reduced motion.
- Bot portraits in `public/bots/` come from the desktop's avatar renderer (`crates/desktop/dino`, `render`), one WebP per bot and presence the page shows (rest, thinking, reading, writing, focused or done), plus a larger `dino-hello.webp`. Icons in `components/site/icons.tsx` are generated from the app's Lucide set. Desktop embeds the service marks from `public/logos/` and the 256px icon from `public/app-icon.png` at compile time. The macOS icon set links to this PNG and the 512px `app/icon.png`. Keep their dimensions intact. See [logo sources](../crates/desktop/assets/providers/README.md) and the licenses in `public/logos/`.

## Visual checks

With the site running on port 3000, run `node landing/scripts/shots.mjs http://localhost:3000` from the repository root using Node 22+ and Chrome. Set `CHROME` to override the default macOS executable. The script saves both themes across five viewport sizes in `dist/brand-shots/`.

The [RushDino portrait set](../assets/mascot/README.md) includes the illustrated references, editable SVG and VectorCraft portraits, and their Rive rigs. The desktop bot renderer and app icon are maintained independently.
