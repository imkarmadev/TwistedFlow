/**
 * Per-node run info for the desktop UI: folds the engine's status events into
 * the latest execution, the last error and two counters. Nothing else is kept,
 * so memory use does not depend on how often a node runs.
 */

/** The parts of an engine status event used here. */
export interface RunStatusEvent {
  status: string;
  output?: unknown;
  error?: string;
  /** Response body that failed schema validation, if any. */
  rawResponse?: unknown;
  /** Identifies one execution. Later executions have higher ids. */
  runId?: number;
  /** Unix milliseconds. */
  startedAt?: number;
  /** Set only on the final event of an execution. */
  durationMs?: number;
  /** Values the node read, keyed by pin name. Final event only. */
  inputs?: Record<string, unknown>;
}

export interface NodeRun {
  runId: number;
  status: "running" | "ok" | "error";
  startedAt: number;
  durationMs?: number;
  inputs?: Record<string, unknown>;
  output?: unknown;
}

export interface NodeRunInfo {
  /** The execution that started last. */
  latest: NodeRun;
  /** Executions that finished, failed ones included. */
  count: number;
  failed: number;
  lastError?: { runId: number; message: string; rawResponse?: unknown };
}

/**
 * Returns `prev` unchanged for events that say nothing about an execution:
 * "pending", extra events a node sends itself, and events from inside a
 * subflow. The engine leaves the run fields out of all of those.
 */
export function applyRunEvent(
  prev: NodeRunInfo | undefined,
  event: RunStatusEvent,
): NodeRunInfo | undefined {
  const { runId, startedAt, durationMs } = event;
  if (runId === undefined || startedAt === undefined) return prev;

  const finished = durationMs !== undefined;
  const failed = finished && event.status === "error";

  // Parallel executions can finish out of order; keep the newest one.
  const latest: NodeRun =
    prev && prev.latest.runId > runId
      ? prev.latest
      : {
          runId,
          status: failed ? "error" : finished ? "ok" : "running",
          startedAt,
          durationMs,
          inputs: event.inputs,
          output: event.output,
        };
  const lastError =
    failed && !(prev?.lastError && prev.lastError.runId > runId)
      ? { runId, message: event.error ?? "Unknown error", rawResponse: event.rawResponse }
      : prev?.lastError;

  return {
    latest,
    count: (prev?.count ?? 0) + (finished ? 1 : 0),
    failed: (prev?.failed ?? 0) + (failed ? 1 : 0),
    lastError,
  };
}

/** Identifies a flow across projects: file names repeat between them. */
export function flowRunKey(projectPath: string, flowId: string): string {
  return JSON.stringify([projectPath, flowId]);
}

/** Run info of the latest run of each flow, by `flowRunKey` and node id. */
export class RunInfoStore {
  private flows = new Map<string, { startedAt: number; nodes: Map<string, NodeRunInfo> }>();

  /** A new run began: forget the previous one. */
  start(flowKey: string, startedAt: number) {
    this.flows.set(flowKey, { startedAt, nodes: new Map() });
  }

  /** Forget a flow. Late events of its run are ignored until `start`. */
  clear(flowKey: string) {
    this.flows.delete(flowKey);
  }

  /** Returns whether anything changed. */
  apply(flowKey: string, nodeId: string, event: RunStatusEvent): boolean {
    const flow = this.flows.get(flowKey);
    // A request handler of a stopped run can still finish after a new run
    // has started. It is not part of the new run.
    if (!flow || (event.startedAt ?? 0) < flow.startedAt) return false;
    const next = applyRunEvent(flow.nodes.get(nodeId), event);
    if (!next) return false;
    flow.nodes.set(nodeId, next);
    return true;
  }

  get(flowKey: string, nodeId: string): NodeRunInfo | undefined {
    return this.flows.get(flowKey)?.nodes.get(nodeId);
  }
}

/** `<1 ms`, `120 ms`, `2.5 s`, `3 min 5 s`. */
export function formatDuration(ms: number): string {
  if (ms < 1) return "<1 ms";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 59_950) return `${(ms / 1000).toFixed(1)} s`;
  const seconds = Math.round(ms / 1000);
  return `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

/** The small line under a node: `120 ms`, `25×` or `25× · 2 failed`. */
export function runLine(info: NodeRunInfo): string {
  if (info.count === 0) return "running…";
  if (info.count === 1 && info.latest.durationMs !== undefined) {
    return formatDuration(info.latest.durationMs);
  }
  return info.failed > 0 ? `${info.count}× · ${info.failed} failed` : `${info.count}×`;
}

/** `Ran 25 times, 2 failed`, or null while the node ran at most once. */
export function runCounter(info: NodeRunInfo): string | null {
  if (info.count < 2) return null;
  return `Ran ${info.count} times${info.failed > 0 ? `, ${info.failed} failed` : ""}`;
}

export const MAX_SHOWN_CHARS = 10_000;

/**
 * Text for showing a value on screen. `hidden` is how many characters were
 * cut off, 0 when the text is complete.
 */
export function previewValue(
  value: unknown,
  max = MAX_SHOWN_CHARS,
): { text: string; hidden: number } {
  const full = JSON.stringify(value, null, 2) ?? "null";
  if (full.length <= max) return { text: full, hidden: 0 };
  return { text: full.slice(0, max), hidden: full.length - max };
}
