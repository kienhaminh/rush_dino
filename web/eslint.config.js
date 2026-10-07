import js from "@eslint/js";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import { defineConfig } from "eslint/config";

export default defineConfig([
  { ignores: ["dist/**", "node_modules/**"] },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [
      js.configs.recommended,
      tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      reactRefresh.configs.vite,
    ],
    languageOptions: { ecmaVersion: 2022, globals: globals.browser },
  },
  {
    files: ["src/components/ui/*.tsx"],
    rules: {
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
  { files: ["vite.config.ts"], languageOptions: { globals: globals.node } },
]);
