import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { isLoopbackHost, useSustainedOffline } =
  await import("./connectionState");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

afterAll(() => {
  GlobalRegistrator.unregister();
});

test("isLoopbackHost detects loopback hostnames only", () => {
  for (const host of [
    "127.0.0.1",
    "localhost",
    "LOCALHOST",
    "::1",
    "[::1]",
    "sub.localhost",
  ]) {
    expect(isLoopbackHost(host)).toBe(true);
  }
  for (const host of ["", "rushdino.ts.net", "192.168.1.5", "example.com"]) {
    expect(isLoopbackHost(host)).toBe(false);
  }
});

test("useSustainedOffline requires consecutive errors when cached data exists and fails immediately without data", async () => {
  type ProbeProps = Parameters<typeof useSustainedOffline>[0];
  let latest = false;
  function Probe(props: ProbeProps) {
    latest = useSustainedOffline(props);
    return null;
  }

  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = async (props: ProbeProps) => {
    await act(async () => {
      root.render(<Probe {...props} />);
    });
  };

  try {
    // Healthy with cached data.
    await render({
      isError: false,
      isFetching: false,
      hasData: true,
      errorUpdateCount: 0,
      dataUpdatedAt: 100,
    });
    expect(latest).toBe(false);

    // 1st error stays online (single hiccup tolerance).
    await render({
      isError: true,
      isFetching: false,
      hasData: true,
      errorUpdateCount: 1,
      dataUpdatedAt: 100,
    });
    expect(latest).toBe(false);

    // 2nd consecutive error marks offline.
    await render({
      isError: true,
      isFetching: false,
      hasData: true,
      errorUpdateCount: 2,
      dataUpdatedAt: 100,
    });
    expect(latest).toBe(true);

    // Stays offline while reconnect attempt is in flight.
    await render({
      isError: true,
      isFetching: true,
      hasData: true,
      errorUpdateCount: 2,
      dataUpdatedAt: 100,
    });
    expect(latest).toBe(true);

    // Recovers immediately once query succeeds.
    await render({
      isError: false,
      isFetching: false,
      hasData: true,
      errorUpdateCount: 2,
      dataUpdatedAt: 200,
    });
    expect(latest).toBe(false);

    // After recovery, another single error stays online.
    await render({
      isError: true,
      isFetching: false,
      hasData: true,
      errorUpdateCount: 3,
      dataUpdatedAt: 200,
    });
    expect(latest).toBe(false);

    // Without cached data, settled error reports offline immediately.
    await render({
      isError: true,
      isFetching: false,
      hasData: false,
      errorUpdateCount: 4,
      dataUpdatedAt: 0,
    });
    expect(latest).toBe(true);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});
