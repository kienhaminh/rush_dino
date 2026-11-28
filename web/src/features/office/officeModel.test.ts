import { expect, test } from "bun:test";
import type { PageSummary, TableBlock } from "./api";
import {
  ancestors,
  boardGroups,
  isLive,
  officeLinkPageId,
  sectionTree,
  slashMatches,
  stripPageHeader,
  trashedPages,
} from "./officeModel";

function page(
  id: string,
  parentId: string | null,
  extra: Partial<PageSummary> = {},
): PageSummary {
  return {
    id,
    parentId,
    section: "team",
    title: id,
    trashed: false,
    createdAt: "2026-11-01T00:00:00Z",
    updatedAt: "2026-11-01T00:00:00Z",
    ...extra,
  };
}

test("the tree leaves out pages in Trash with their children", () => {
  const pages = [
    page("product", null),
    page("notes", "product"),
    page("old", null, { trashed: true }),
    page("old-child", "old"),
    page("mine", null, { section: "private" }),
  ];
  const team = sectionTree(pages, "team");
  expect(team.map((node) => node.page.id)).toEqual(["product"]);
  expect(team[0]?.children.map((node) => node.page.id)).toEqual(["notes"]);
  expect(sectionTree(pages, "private").map((node) => node.page.id)).toEqual([
    "mine",
  ]);
  expect(trashedPages(pages).map((p) => p.id)).toEqual(["old"]);
  expect(isLive(pages, "old-child")).toBe(false);
  expect(isLive(pages, "notes")).toBe(true);
  expect(ancestors(pages, "notes").map((p) => p.id)).toEqual(["product"]);
});

test("the slash menu filters by what follows the slash", () => {
  expect(slashMatches("hello")).toBeNull();
  expect(slashMatches("/")?.length).toBe(5);
  expect(slashMatches("/tab")?.map((o) => o.type)).toEqual(["table"]);
  expect(slashMatches("/to")?.map((o) => o.type)).toEqual(["todo"]);
});

test("a board groups rows by the group column, with No value last", () => {
  const table: TableBlock = {
    name: "Changes",
    columns: [
      { id: "name", name: "Name" },
      { id: "kind", name: "Type" },
    ],
    rows: [
      { id: "1", cells: { name: "Upload", kind: "Fix" } },
      { id: "2", cells: { name: "Board", kind: "Feature" } },
      { id: "3", cells: { name: "IME", kind: "Fix" } },
      { id: "4", cells: { name: "Later" } },
    ],
    view: "board",
  };
  const groups = boardGroups(table);
  expect(groups.map((g) => [g.label, g.rows.length])).toEqual([
    ["Fix", 2],
    ["Feature", 1],
    ["No value", 1],
  ]);
});

test("the page line the server adds is not shown back to the operator", () => {
  expect(stripPageHeader("[Office page: p1 | Title: Notes]\n\nHi")).toBe("Hi");
  expect(stripPageHeader("Plain")).toBe("Plain");
  expect(
    stripPageHeader("[Office page: p1 | Title: Q1] plan]\n\nShorter?"),
  ).toBe("Shorter?");
});

test("an Office page link names its page", () => {
  expect(officeLinkPageId("/spaces/office/p1")).toBe("p1");
  expect(officeLinkPageId("/spaces/office/p%201/")).toBe("p 1");
  expect(officeLinkPageId("/spaces/office")).toBeNull();
  expect(officeLinkPageId("/spaces/office/p1/edit")).toBeNull();
  expect(officeLinkPageId("/board")).toBeNull();
});
