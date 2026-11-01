import js from "@eslint/js";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import { defineConfig } from "eslint/config";
import { plugin as shadcn } from "@shadcn/lint";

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
      shadcn: { note: "Use DESIGN.md and the variants in src/components/ui." },
    },
    rules: {
      "shadcn/no-raw-colors": "error",
      "shadcn/no-restyle": ["error", { allow: ["layout"] }],
    },
  },
  {
    files: ["src/components/ui/*.tsx"],
    rules: {
      "shadcn/no-restyle": "off",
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
