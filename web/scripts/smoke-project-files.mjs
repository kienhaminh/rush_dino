import assert from "node:assert/strict";
import { mkdir, writeFile, unlink, readFile } from "node:fs/promises";
import { join } from "node:path";

const storageMarkdown = `---
title: Storage decision
owner: platform
status: accepted
---

# Storage decision

Keep repository files as the source of truth. This has **bold**, *italic*, and ~~retired~~ formatting, with ${"`"}inline code${"`"} and a [safe link](https://example.com/docs).

| Area | Decision | Notes |
| --- | --- | --- |
| Source | Repository | Keep the original file |
| Search | Indexed | A deliberately long note makes this table wider than a phone viewport: thiscellhasanunbreakablevaluewithmorethanonehundredcharacterswhichmustscrollinsideitsownmobiletablewrapper |

1. Keep files in place
   - Read Markdown safely
   - Preserve the folder tree
2. Refresh when requested
   1. Discover additions
   2. Remove deleted files

> The repository stays authoritative.
>
> Readers never edit this document.

- [ ] Review the source file
- [x] Keep it read-only

Local documents: [Project instructions](../../AGENTS.md), [Outside root](../../../outside.md), [Missing document](missing.md), [Non-Markdown](../ignored.txt).

Unsafe link: [run this](javascript:alert(1))

<img id="markdown-injected" src="x" onerror="window.__markdownInjected = true">

${"`".repeat(3)}html
<section>literal code HTML remains text</section>
${"`".repeat(3)}
`;
const storageMetadata =
  "title: Storage decision\nowner: platform\nstatus: accepted";

export async function smokeProjectFiles({
  base,
  temporary,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
}) {
  const root = join(temporary, "Project Markdown");
  await mkdir(join(root, "docs", "adr"), { recursive: true });
  await mkdir(join(root, "node_modules", "vendor"), { recursive: true });
  await writeFile(
    join(root, "AGENTS.md"),
    "# Project instructions\n\nUse the glossary vocabulary.",
  );
  await writeFile(
    join(root, "docs", "adr", "0001-storage.markdown"),
    storageMarkdown,
  );
  await writeFile(join(root, "docs", "ignored.txt"), "Not Markdown.");
  await writeFile(
    join(root, "node_modules", "vendor", "README.md"),
    "Dependency file must not appear.",
  );
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "Main composer",
  );
  await click("New project");
  await input('[role="dialog"] input[name="name"]', "Markdown project");
  await input('[role="dialog"] input[name="path"]', root);
  await click("Create project");
  await wait(
    `document.querySelector('h1')?.textContent === 'Markdown project'`,
    "created Project",
  );
  await click("Library");
  await wait(
    `!!document.querySelector('[aria-label="Read project document AGENTS.md"]')`,
    "automatic Markdown discovery",
  );
  await evaluate(
    `[...document.querySelectorAll('[role="tab"]')].find(node => node.textContent.trim().startsWith("Project files")).click()`,
  );
  await wait(
    `!!document.querySelector('[aria-label="Read project document docs/adr/0001-storage.markdown"]')`,
    "nested folder tree",
  );
  const tree = await evaluate(
    `document.querySelector('[aria-label="Library documents"]').textContent`,
  );
  assert.ok(
    tree.includes("Project Markdown") &&
      tree.includes("docs") &&
      tree.includes("adr"),
  );
  assert.ok(!tree.includes("ignored.txt") && !tree.includes("node_modules"));
  await click("Read project document docs/adr/0001-storage.markdown");
  await wait(
    `document.querySelector('.project-file-reader')?.textContent.includes('Keep repository files as the source of truth.')`,
    "CommonMark document reader",
  );

  assert.equal(
    await evaluate(
      `!!document.querySelector('.project-library-outline summary[aria-label="Library folder library/"]')`,
    ),
    false,
    "Library has no synthetic library/ folder",
  );
  assert.equal(
    await evaluate(`!!document.querySelector('.document-markdown')`),
    true,
    "document uses the Markdown reader",
  );
  const markdownShape = await evaluate(`(()=>{
    const markdown=document.querySelector('.document-markdown');
    const table=markdown?.querySelector('.document-markdown-table table');
    const ordered=markdown?.querySelector('ol');
    const quote=markdown?.querySelector('blockquote');
    const tasks=[...markdown?.querySelectorAll('input[type="checkbox"]')??[]];
    const code=[...markdown?.querySelectorAll('pre code')??[]].find(node=>node.textContent.includes('literal code HTML remains text'));
    return {
      tableRows:table?.querySelectorAll('tbody tr').length??0,
      nestedList:!!ordered?.querySelector('li > ul, li > ol'),
      quote:quote?.textContent.includes('The repository stays authoritative.')??false,
      tasks:tasks.map(node=>({disabled:node.disabled,checked:node.checked})),
      strike:!!markdown?.querySelector('del, s'),
      bold:!!markdown?.querySelector('strong'),
      italic:!!markdown?.querySelector('em'),
      inlineCode:!!markdown?.querySelector('code.md-inline-code'),
      safeLink:markdown?.querySelector('a[href="https://example.com/docs"]')?.textContent??null,
      unsafeLink:!!markdown?.querySelector('a[href^="javascript:"]'),
      injectedNode:!!markdown?.querySelector('#markdown-injected'),
      literalCode:code?.textContent??null,
      copyCode:!![...markdown?.querySelectorAll('button')??[]].find(node=>node.getAttribute('aria-label')==='Copy code'),
    };
  })()`);
  assert.equal(
    markdownShape.tableRows,
    2,
    "Markdown table renders as table rows",
  );
  assert.equal(
    markdownShape.nestedList,
    true,
    "nested ordered and unordered lists render",
  );
  assert.equal(markdownShape.quote, true, "blockquote renders semantically");
  assert.deepEqual(
    markdownShape.tasks,
    [
      { disabled: true, checked: false },
      { disabled: true, checked: true },
    ],
    "task-list checkboxes are disabled and preserve their checked state",
  );
  assert.equal(
    markdownShape.strike,
    true,
    "GFM strikethrough renders semantically",
  );
  assert.equal(
    markdownShape.bold,
    true,
    "bold inline formatting renders semantically",
  );
  assert.equal(
    markdownShape.italic,
    true,
    "italic inline formatting renders semantically",
  );
  assert.equal(
    markdownShape.inlineCode,
    true,
    "inline code renders semantically",
  );
  assert.equal(
    markdownShape.safeLink,
    "safe link",
    "safe link keeps its destination",
  );
  assert.equal(
    markdownShape.unsafeLink,
    false,
    "javascript links are not active",
  );
  assert.equal(
    markdownShape.injectedNode,
    false,
    "raw HTML does not create an injected node",
  );
  assert.equal(
    markdownShape.literalCode,
    "<section>literal code HTML remains text</section>",
    "fenced code preserves literal HTML",
  );
  assert.equal(
    markdownShape.copyCode,
    true,
    "fenced code keeps the Copy code action",
  );
  const frontmatter = await evaluate(`(()=>{
    const details=document.querySelector('details.document-frontmatter');
    return {exists:!!details,collapsed:details?.open===false,label:details?.querySelector('summary')?.textContent.trim()??null};
  })()`);
  assert.deepEqual(
    frontmatter,
    { exists: true, collapsed: true, label: "Metadata" },
    "YAML frontmatter starts collapsed under Metadata",
  );
  await evaluate(
    `document.querySelector('details.document-frontmatter > summary').click()`,
  );
  assert.equal(
    await evaluate(
      `document.querySelector('details.document-frontmatter pre code')?.textContent`,
    ),
    storageMetadata,
    "opening Metadata reveals the exact YAML frontmatter",
  );
  await screenshot("project-markdown-reader-desktop");
  await input('[aria-label="Search the Library"]', "no-such-document-qa");
  await wait(
    `document.querySelector('[aria-label="Library documents"]')?.textContent.includes('No results for') && document.querySelector('.project-library-reader')?.textContent.includes('outside these results')`,
    "empty search explains the retained reader",
  );
  await screenshot("project-library-no-results");
  await input('[aria-label="Search the Library"]', "");
  for (const label of ["Outside root", "Missing document", "Non-Markdown"]) {
    await evaluate(
      `[...document.querySelectorAll('.document-markdown a')].find(node=>node.textContent===${JSON.stringify(label)}).click()`,
    );
    await wait(
      `!!document.querySelector('.project-library-link-notice[role="status"]') && document.querySelector('.project-file-reader')?.textContent.includes('Storage decision')`,
      "unsupported local link stays in the reader",
    );
  }
  await evaluate(
    `[...document.querySelectorAll('.document-markdown a')].find(node=>node.textContent==='Project instructions').click()`,
  );
  await wait(
    `document.querySelector('.project-file-reader')?.textContent.includes('Use the glossary vocabulary.')`,
    "relative parent link opens a document within the registered root",
  );
  assert.ok(
    (await evaluate("(location.pathname + location.search)")).includes("tab=library"),
    "relative document link keeps the Library route",
  );
  await click("Read project document docs/adr/0001-storage.markdown");
  await wait(
    `document.querySelector('.project-file-reader')?.textContent.includes('Storage decision')`,
    "return to source document",
  );
  pass(
    "Library explains empty searches and resolves relative Markdown links without navigating outside the registered root",
  );

  await writeFile(
    join(root, "docs", "adr", "0001-storage.markdown"),
    storageMarkdown.replace(
      "Keep repository files as the source of truth.",
      "Updated original Markdown on disk.",
    ),
  );
  await writeFile(
    join(root, "GLOSSARY.MD"),
    "# Glossary\n\nWorkspace means this project folder.",
  );
  await click("Refresh Library");
  await wait(
    `!!document.querySelector('[aria-label="Read project document GLOSSARY.MD"]') && document.querySelector('.project-file-reader')?.textContent.includes('Updated original Markdown on disk.')`,
    "refresh additions and changed content",
  );
  await input('[aria-label="Search the Library"]', "glossary");
  await wait(
    `!!document.querySelector('[aria-label="Read project document GLOSSARY.MD"]') && !document.querySelector('[aria-label="Read project document AGENTS.md"]')`,
    "search project Markdown",
  );
  await click("Read project document GLOSSARY.MD");
  await wait(
    `document.querySelector('.project-file-reader')?.textContent.includes('Workspace means this project folder.')`,
    "selected glossary",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth <= innerWidth`),
    "Library fits mobile",
  );
  await unlink(join(root, "GLOSSARY.MD"));
  await click("Refresh Library");
  await wait(
    `!document.querySelector('[aria-label="Read project document GLOSSARY.MD"]') && document.querySelector('.project-file-reader')?.textContent.includes('no longer in the scan')`,
    "deleted document is removed",
  );
  await input('[aria-label="Search the Library"]', "");
  await click("Read project document docs/adr/0001-storage.markdown");
  await wait(
    `document.querySelector('.document-markdown-table table tbody tr') && document.querySelector('.project-file-reader')?.textContent.includes('Updated original Markdown on disk.')`,
    "updated rich document before mobile capture",
  );
  const mobileTable = await evaluate(`(()=>{
    const wrapper=document.querySelector('.document-markdown-table [data-slot="table-container"]');
    return wrapper?{
      scrolls:wrapper.scrollWidth>wrapper.clientWidth,
      overflow:getComputedStyle(wrapper).overflowX,
      pageFits:document.documentElement.scrollWidth<=innerWidth,
    }:null;
  })()`);
  assert.ok(mobileTable, "wide Markdown table has a scroll wrapper on mobile");
  assert.equal(
    mobileTable.scrolls,
    true,
    "wide table scrolls inside its wrapper on mobile",
  );
  assert.ok(
    ["auto", "scroll"].includes(mobileTable.overflow),
    `table wrapper allows horizontal scrolling: ${mobileTable.overflow}`,
  );
  assert.equal(
    mobileTable.pageFits,
    true,
    "wide table does not widen the mobile page",
  );
  await evaluate(
    `document.querySelector('.project-file-reader').scrollIntoView({block:'start'})`,
  );
  await screenshot("project-markdown-reader-mobile");
  assert.match(
    await readFile(join(root, "AGENTS.md"), "utf8"),
    /Use the glossary/,
  );
  pass(
    "Project creation discovers Markdown in place, preserves folder trees, filters generated files, and refreshes changed or deleted originals on desktop/mobile",
  );
}
