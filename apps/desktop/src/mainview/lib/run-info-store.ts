/**
 * Run info of every flow, by flow filename and node id. In memory only.
 *
 * Lives outside React and listens to all flows, not just the open one, so
 * counters stay right when the user switches flows during a run. Only the
 * nodes whose info changed re-render.
 */

import { useCallback, useSyncExternalStore } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { applyRunEvent, type NodeRunInfo, type RunStatusEvent } from "@twistedflow/core";

interface FlowRun {
  /** When the run started, in Unix ms on the backend's clock. */
  startedAt: number;
  nodes: Map<string, NodeRunInfo>;
}

const flows = new Map<string, FlowRun>();
const subscribers = new Set<() => void>();
let notifyScheduled = false;

/** At most one update per frame, however fast the events arrive. */
function notify() {
  if (notifyScheduled) return;
  notifyScheduled = true;
  requestAnimationFrame(() => {
    notifyScheduled = false;
    for (const subscriber of subscribers) subscriber();
  });
}

function subscribe(subscriber: () => void) {
  subscribers.add(subscriber);
  return () => {
    subscribers.delete(subscriber);
  };
}

/** Forget the previous run of a flow. */
export function clearRunInfo(flowId: string) {
  flows.delete(flowId);
  notify();
}

/** Start collecting. Call once, from the app root. */
export async function listenForRunInfo(): Promise<UnlistenFn> {
  const unlisteners = await Promise.all([
    listen<{ flowId: string; startedAt: number }>("flow:started", (e) => {
      flows.set(e.payload.flowId, { startedAt: e.payload.startedAt, nodes: new Map() });
      notify();
    }),
    listen<RunStatusEvent & { flowId: string; nodeId: string }>("flow:status", (e) => {
      const { flowId, nodeId, ...event } = e.payload;
      const flow = flows.get(flowId);
      // A request handler of a stopped run can still finish after a new run
      // has started. It is not part of the new run.
      if (!flow || (event.startedAt ?? 0) < flow.startedAt) return;
      const next = applyRunEvent(flow.nodes.get(nodeId), event);
      if (!next) return;
      flow.nodes.set(nodeId, next);
      notify();
    }),
  ]);
  return () => {
    for (const unlisten of unlisteners) unlisten();
  };
}

export function useNodeRunInfo(
  flowId: string | null,
  nodeId: string | undefined,
): NodeRunInfo | undefined {
  const getSnapshot = useCallback(
    () => (flowId && nodeId ? flows.get(flowId)?.nodes.get(nodeId) : undefined),
    [flowId, nodeId],
  );
  return useSyncExternalStore(subscribe, getSnapshot);
}
