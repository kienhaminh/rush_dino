import js from "@eslint/js";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import { defineConfig } from "eslint/config";
import { plugin as shadcn } from "@shadcn/lint";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

// Classes declared in the app's own stylesheets. Tailwind cannot see them, so
// no-unknown-classes accepts exactly these; any other class name is a typo or
// a style that has not been written yet.
const stylesheetClasses = (dir) =>
  readdirSync(dir, { recursive: true })
    .filter((file) => file.endsWith(".css"))
    .flatMap(
      (file) =>
        readFileSync(join(dir, file), "utf8")
          .replace(/\/\*[\s\S]*?\*\//g, "")
          .replace(/\{[^{}]*\}/g, "{}")
          .match(/\.-?[A-Za-z_][\w-]*/g) ?? [],
    )
    .map((selector) => selector.slice(1));
const declaredClasses = [...new Set(stylesheetClasses("src"))];

export default defineConfig([
  {
    ignores: [
      "dist/**",
      "dist-panel/**",
      "public/openui/**",
      "node_modules/**",
    ],
  },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [
      js.configs.recommended,
      tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      reactRefresh.configs.vite,
    ],
    languageOptions: { ecmaVersion: 2022, globals: globals.browser },
    plugins: { shadcn },
    settings: {
      shadcn: {
        note: "Use DESIGN.md, the tokens in src/styles/tokens.css and the variants in src/components/ui.",
      },
    },
    rules: {
      "shadcn/no-raw-colors": "error",
      "shadcn/no-restyle": ["error", { allow: ["layout"] }],
      "shadcn/no-arbitrary-values": [
        "error",
        {
          // Spacing uses the 4-pt scale classes (p-1 = 4px). Layout sizes stay
          // open; transition property lists and the font-metric line height
          // carry no token.
          allow: [
            "layout",
            "transition-*",
            "[line-height:normal]",
            "rounded-[inherit]",
            // A step count on the spacing scale, passed by the caller.
            "gap-[--spacing(var(--gap))]",
          ],
        },
      ],
      "shadcn/no-inline-styles": [
        "error",
        {
          // Measured geometry (chart sizes, graph node boxes, bar lengths) is
          // data, not style. Colour, type and spacing never come inline: pass a
          // custom property and style it in CSS.
          allow: [
            "width",
            "height",
            "minHeight",
            "left",
            "top",
            "transform",
            "opacity",
            "maskImage",
          ],
        },
      ],
      "shadcn/no-unknown-classes": ["error", { allow: declaredClasses }],
      "shadcn/require-static-classes": "error",
    },
  },
  {
    files: ["src/components/ui/*.tsx"],
    rules: {
      // The primitives define the variants, so they compose classes with cn().
      "shadcn/no-restyle": "off",
      "shadcn/require-static-classes": "off",
      "react-refresh/only-export-components": [
        "error",
        {
          allowExportNames: [
            "buttonVariants",
            "badgeVariants",
            "markerVariants",
            "tabsListVariants",
            "toggleVariants",
            "useSidebar",
            "useMessageScroller",
            "useMessageScrollerScrollable",
            "useMessageScrollerVisibility",
          ],
        },
      ],
    },
  },
  {
    // The mascot is fixed brand artwork, not a themeable interface control.
    files: ["src/features/chat/MascotAvatar.tsx"],
    rules: { "shadcn/no-raw-colors": "off" },
  },
  {
    files: [
      "src/features/intelligent-ui/library.tsx",
      "src/features/intelligent-ui/panel.tsx",
    ],
    rules: { "react-refresh/only-export-components": "off" },
  },
  { files: ["vite.config.ts"], languageOptions: { globals: globals.node } },
]);
