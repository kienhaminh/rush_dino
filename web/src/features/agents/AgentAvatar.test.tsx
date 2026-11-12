import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { AgentAvatar } from "./AgentAvatar";

test("agent identity renders an initial without a query client or avatar download", () => {
  for (const [props, initial] of [
    [{ id: "rex" }, "R"],
    [{ id: "old-id", name: "  Đạt", size: 26 }, "Đ"],
    [{ id: "bronto", name: " " }, "B"],
    [{ id: "", name: "  " }, "?"],
  ] as const) {
    const markup = renderToStaticMarkup(<AgentAvatar {...props} />);
    expect(markup).toContain(`>${initial}</span>`);
    expect(markup).toContain('aria-hidden="true"');
    expect(markup).not.toContain("<svg");
    expect(markup).toContain(`width:${"size" in props ? props.size : 44}px`);
  }
});
