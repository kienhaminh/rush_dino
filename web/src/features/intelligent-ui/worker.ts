import "./csp";
import { admitPanel } from "./admission";

type ValidationRequest = { panel: unknown };

const workerScope = self as unknown as {
  onmessage: ((event: MessageEvent<ValidationRequest>) => void) | null;
  postMessage: (value: unknown) => void;
};
workerScope.onmessage = (event: MessageEvent<ValidationRequest>) => {
  // Hosts verify SHA-256 before mounting. Opaque workers have no SubtleCrypto.
  try {
    const { source } = admitPanel(event.data?.panel);
    workerScope.postMessage({ ok: true, source });
  } catch (error) {
    workerScope.postMessage({
      ok: false,
      error: error instanceof Error ? error.message : "Panel validation failed",
    });
  }
};
