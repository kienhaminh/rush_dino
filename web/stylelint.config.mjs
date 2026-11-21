// Design-token gate for the app's CSS. shadcn/lint checks class names in TSX;
// this checks the values written in stylesheets. Raw values live only in
// src/styles/tokens.css (docs/design.md); every other stylesheet reads a token.
const token = (prefix) => `var\\(--${prefix}-[a-z]+\\)`;
// A hairline or ring: zero blur, coloured by a token. Blurred shadows are
// elevation and must use var(--elevation-float).
const ring =
  "(inset )?-?[\\d.]+(px)? -?[\\d.]+(px)? 0( [\\d.]+px)? (var|color-mix)\\(.+?\\)";
// Spacing sits on the 4-pt grid: 0, 1–2 px optical nudges, then multiples of 4.
const space =
  "(-?(0|1px|2px|((\\d*[02468])?[048]|\\d*[13579][26])px|[\\d.]+(em|%))|auto|inherit|(var|calc|max|min|env)\\(.+?\\))";
// A literal time anywhere in a transition or animation shorthand.
const literalTime = "/(^|[\\s,])(?!0s\\b)\\d*\\.?\\d+m?s\\b/";

export default {
  ignoreFiles: ["dist/**", "src/styles/tokens.css"],
  rules: {
    "color-no-hex": true,
    "color-named": "never",
    "function-disallowed-list": [
      "rgb",
      "rgba",
      "hsl",
      "hsla",
      "hwb",
      "lab",
      "lch",
      "oklab",
      "oklch",
    ],
    "declaration-property-value-allowed-list": {
      "font-size": [`/^${token("type")}$/`, "inherit", "/^[\\d.]+em$/"],
      "font-weight": ["400", "500", "600", "inherit"],
      // 0.01ms is the reduced-motion override in styles/motion.css.
      "/^(transition|animation)-duration$/": [
        `/^${token("motion")}$/`,
        "0.01ms",
      ],
      "/^border(-[a-z]+)*-radius$/": [
        `/^((${token("corner")}|0|50%|inherit)\\s*)+$/`,
      ],
      "/^(padding|margin|gap|row-gap|column-gap)(-[a-z]+)*$/": [
        `/^${space}(\\s+${space})*$/`,
      ],
      "box-shadow": [
        "none",
        `/^(${ring}|var\\(--elevation-float\\))(,\\s*(${ring}|var\\(--elevation-float\\)))*$/`,
      ],
    },
    "declaration-property-value-disallowed-list": {
      "/^(transition|animation)$/": [literalTime],
      // The font shorthand takes its size from a type role too.
      font: ["/\\d(px|rem|pt)\\b/"],
    },
  },
};
