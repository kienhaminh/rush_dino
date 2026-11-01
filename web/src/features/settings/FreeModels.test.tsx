import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { NewTag } from "./FreeModels";

const now = 1_800_000_000;
const day = 24 * 60 * 60;
const tag = (since: number | null) =>
  renderToStaticMarkup(<NewTag since={since} now={now} />).replace(
    /<[^>]+>/g,
    "",
  );

test("tags a model from the last week with how long ago it turned up", () => {
  expect(tag(now - 3600)).toBe("New · today");
  expect(tag(now - 6 * day - 3600)).toBe("New · 6d ago");
});

test("leaves an older model, a future date or no date untagged", () => {
  expect(tag(now - 7 * day)).toBe("");
  expect(tag(now + day)).toBe("");
  expect(tag(null)).toBe("");
});
