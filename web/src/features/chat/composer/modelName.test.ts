import { expect, test } from "bun:test";
import { modelDisplayName } from "./modelName";

test("model names read as words, never as raw IDs", () => {
  expect(modelDisplayName("claude-sonnet-4-5-20250929")).toBe(
    "Claude Sonnet 4.5",
  );
  expect(modelDisplayName("gpt-5.1-mini")).toBe("GPT 5.1 Mini");
  expect(modelDisplayName("google/gemini-2.5-pro")).toBe("Gemini 2.5 Pro");
  expect(modelDisplayName("llama3.3:70b")).toBe("Llama3.3 (70B)");
  expect(modelDisplayName("o4-mini")).toBe("O4 Mini");
  expect(modelDisplayName("deepseek/deepseek-v3.2")).toBe("DeepSeek V3.2");
  // The provider's own name wins, without OpenRouter's vendor prefix.
  expect(
    modelDisplayName("google/gemini-2.5-pro", "Google: Gemini 2.5 Pro"),
  ).toBe("Gemini 2.5 Pro");
  expect(modelDisplayName("claude-opus-4-5", "Claude Opus 4.5")).toBe(
    "Claude Opus 4.5",
  );
});
