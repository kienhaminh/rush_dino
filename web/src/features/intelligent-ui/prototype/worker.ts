import { createParser } from "@openuidev/lang-core";
self.onmessage = (event) => {
  try {
    const { source, schema } = event.data;
    if (
      typeof source !== "string" ||
      new TextEncoder().encode(source).length > 65_536
    )
      throw new Error("Source exceeds 64 KiB");
    const result = createParser(schema).parse(source);
    if (
      !result.root ||
      result.meta.incomplete ||
      result.meta.errors.length ||
      result.meta.unresolved.length ||
      result.queryStatements.length ||
      result.mutationStatements.length
    )
      throw new Error("Unsupported or incomplete panel");
    self.postMessage({ ok: true });
  } catch (error) {
    self.postMessage({ ok: false, error: String(error) });
  }
};
