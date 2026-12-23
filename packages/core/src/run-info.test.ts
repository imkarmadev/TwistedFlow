import { describe, expect, test } from "bun:test";
import {
  applyRunEvent,
  flowRunKey,
  formatDuration,
  previewValue,
  RunInfoStore,
  runCounter,
  runLine,
  type NodeRunInfo,
  type RunStatusEvent,
} from "./run-info.js";

const fold = (events: RunStatusEvent[]) =>
  events.reduce<NodeRunInfo | undefined>(applyRunEvent, undefined);

const running = (runId: number): RunStatusEvent => ({ status: "running", runId, startedAt: runId });
const ok = (runId: number, output?: unknown): RunStatusEvent => ({
  status: "ok", runId, startedAt: runId, durationMs: 120, inputs: { n: runId }, output,
});
const failed = (runId: number, error: string): RunStatusEvent => ({
  status: "error", runId, startedAt: runId, durationMs: 5, inputs: { n: runId }, error,
});

describe("applyRunEvent", () => {
  test("keeps the latest execution with its inputs and output", () => {
    const info = fold([running(1), ok(1, "a"), running(2), ok(2, "b")])!;
    expect(info.count).toBe(2);
    expect(info.latest).toEqual({
      runId: 2, status: "ok", startedAt: 2, durationMs: 120, inputs: { n: 2 }, output: "b",
    });
  });

  test("ignores events without run info", () => {
    expect(fold([{ status: "pending" }])).toBeUndefined();
    const before = fold([ok(1)]);
    expect(applyRunEvent(before, { status: "ok", output: 1 })).toBe(before);
  });

  test("keeps the last error after later successes", () => {
    const info = fold([failed(1, "first"), failed(2, "second"), ok(3)])!;
    expect(info.latest.status).toBe("ok");
    expect(info.lastError?.message).toBe("second");
    expect(info.failed).toBe(2);
  });

  test("handles parallel executions finishing out of order", () => {
    const info = fold([running(1), running(2), failed(2, "newer"), failed(1, "older")])!;
    expect(info.count).toBe(2);
    expect(info.latest.runId).toBe(2);
    expect(info.latest.inputs).toEqual({ n: 2 });
    expect(info.latest.output).toBeUndefined();
    expect(info.lastError?.message).toBe("newer");
  });

  test("a running node has a start time but no duration", () => {
    const info = fold([running(7)])!;
    expect(info.latest.startedAt).toBe(7);
    expect(info.latest.durationMs).toBeUndefined();
    expect(info.count).toBe(0);
  });
});

describe("RunInfoStore", () => {
  const a = flowRunKey("/projects/a", "main.flow.json");
  const b = flowRunKey("/projects/b", "main.flow.json");

  test("keeps projects apart when flow and node ids match", () => {
    const store = new RunInfoStore();
    store.start(a, 0);
    store.apply(a, "start-1", ok(1, "from a"));
    expect(store.get(b, "start-1")).toBeUndefined();

    // A keeps running while B runs too.
    store.start(b, 0);
    store.apply(a, "start-1", ok(2, "late from a"));
    expect(store.get(b, "start-1")).toBeUndefined();
    expect(store.get(a, "start-1")?.count).toBe(2);
  });

  test("a cleared flow stays empty until its next run", () => {
    const store = new RunInfoStore();
    store.start(a, 0);
    store.apply(a, "n", ok(1));
    store.clear(a);
    store.apply(a, "n", ok(2));
    expect(store.get(a, "n")).toBeUndefined();
    store.start(a, 3);
    store.apply(a, "n", ok(3));
    expect(store.get(a, "n")?.count).toBe(1);
  });

  test("a new run drops old info and late events of the old run", () => {
    const store = new RunInfoStore();
    store.start(a, 0);
    store.apply(a, "n", ok(1));
    store.start(a, 5);
    expect(store.get(a, "n")).toBeUndefined();
    store.apply(a, "n", ok(4));
    expect(store.get(a, "n")).toBeUndefined();
  });
});

describe("text", () => {
  test("node line", () => {
    expect(runLine(fold([running(1)])!)).toBe("running…");
    expect(runLine(fold([ok(1)])!)).toBe("120 ms");
    const many = Array.from({ length: 23 }, (_, i) => ok(i + 1));
    expect(runLine(fold(many)!)).toBe("23×");
    expect(runLine(fold([...many, failed(24, "x"), failed(25, "y")])!)).toBe("25× · 2 failed");
  });

  test("counter only after more than one execution", () => {
    expect(runCounter(fold([ok(1)])!)).toBeNull();
    expect(runCounter(fold([ok(1), ok(2)])!)).toBe("Ran 2 times");
    expect(runCounter(fold([ok(1), failed(2, "x")])!)).toBe("Ran 2 times, 1 failed");
  });

  test("durations", () => {
    expect([0, 120, 2500, 59_990, 185_000].map(formatDuration)).toEqual([
      "<1 ms", "120 ms", "2.5 s", "1 min 0 s", "3 min 5 s",
    ]);
  });

  test("previews shorten large values and say by how much", () => {
    expect(previewValue({ a: 1 })).toEqual({ text: '{\n  "a": 1\n}', hidden: 0 });
    expect(previewValue("x".repeat(20), 10)).toEqual({ text: '"xxxxxxxxx', hidden: 12 });
    expect(previewValue(undefined).text).toBe("null");
  });
});
