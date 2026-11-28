import { expect, test } from "bun:test";
import {
  buildTree,
  docFiles,
  isImage,
  languageFor,
  parsePatch,
  resolveProjectPath,
  splitHighlighted,
} from "./buildFiles";

test("buildTree nests paths with folders before files", () => {
  const tree = buildTree(["src/b.ts", "README.md", "src/a/x.ts", "src/a.ts"]);
  expect(tree.map((n) => n.name)).toEqual(["src", "README.md"]);
  const src = tree[0]!;
  expect(src.children!.map((n) => n.path)).toEqual([
    "src/a",
    "src/a.ts",
    "src/b.ts",
  ]);
  expect(src.children![0]!.children!.map((n) => n.path)).toEqual([
    "src/a/x.ts",
  ]);
});

test("docFiles lists Markdown with README and top-level guides first", () => {
  expect(
    docFiles(["web/README.md", "docs/z.md", "AGENTS.md", "README.md", "a.ts"]),
  ).toEqual(["README.md", "AGENTS.md", "docs/z.md", "web/README.md"]);
});

test("parsePatch numbers both sides from each hunk", () => {
  const lines = parsePatch(
    [
      "diff --git a/a.txt b/a.txt",
      "--- a/a.txt",
      "+++ b/a.txt",
      "@@ -1,2 +1,3 @@",
      " one",
      "-two",
      "+2",
      "+three",
      "\\ No newline at end of file",
    ].join("\n"),
  );
  expect(lines).toEqual([
    { kind: "hunk", text: "@@ -1,2 +1,3 @@" },
    { kind: "context", text: "one", oldLine: 1, newLine: 1 },
    { kind: "del", text: "two", oldLine: 2, newLine: null },
    { kind: "add", text: "2", oldLine: null, newLine: 2 },
    { kind: "add", text: "three", oldLine: null, newLine: 3 },
  ]);
});

test("languageFor picks a language by file name", () => {
  expect(languageFor("src/App.tsx")).toBe("typescript");
  expect(languageFor("Cargo.toml")).toBe("ini");
  expect(languageFor("deploy/Dockerfile")).toBe("dockerfile");
  expect(languageFor("LICENSE")).toBeNull();
  expect(languageFor("notes.weird")).toBeNull();
});

test("splitHighlighted keeps text as text and carries a scope across lines", () => {
  expect(
    splitHighlighted(
      '<span class="hljs-comment">/* a\nb */</span> x &lt; <span class="hljs-string">&quot;&amp;&quot;</span>',
    ),
  ).toEqual([
    [{ text: "/* a", className: "hljs-comment" }],
    [
      { text: "b */", className: "hljs-comment" },
      { text: " x < " },
      { text: '"&"', className: "hljs-string" },
    ],
  ]);
});

test("highlightLines colours code without turning it into markup", async () => {
  const { highlightLines } = await import("./highlight");
  const lines = highlightLines('const a = "<b>";\nlet n = 1;', "typescript");
  expect(lines).toHaveLength(2);
  expect(lines[0]).toContainEqual({ text: "const", className: "hljs-keyword" });
  expect(lines[0]!.map((s) => s.text).join("")).toBe('const a = "<b>";');
});

test("isImage takes raster images only, in any letter case", () => {
  expect(
    [
      "a.png",
      "b.JPG",
      "c.jpeg",
      "d.gif",
      "e.webp",
      "f.avif",
      "g.bmp",
      "h.ico",
    ].every(isImage),
  ).toBe(true);
  expect(["logo.svg", "page.html", "a.png.txt", "png"].some(isImage)).toBe(
    false,
  );
});

test("resolveProjectPath follows a Markdown link inside the project only", () => {
  expect(resolveProjectPath("docs/guide/a.md", "../img/x.png")).toBe(
    "docs/img/x.png",
  );
  expect(resolveProjectPath("README.md", "./assets/a%20b.png?raw=1")).toBe(
    "assets/a b.png",
  );
  expect(resolveProjectPath("docs/a.md", "../../x.png")).toBeNull();
  for (const src of [
    "https://x.test/a.png",
    "//x.test/a.png",
    "/etc/a.png",
    "data:image/png;base64,AA",
    "../.git/a.png",
  ])
    expect(resolveProjectPath("docs/a.md", src)).toBeNull();
});
