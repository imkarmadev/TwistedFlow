/**
 * Run info of every flow, in memory only.
 *
 * Lives outside React and listens to all flows, not just the open one, so
 * counters stay right when the user switches flows during a run. Only the
 * nodes whose info changed re-render.
 */

import { useCallback, useSyncExternalStore } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  flowRunKey,
  RunInfoStore,
  type NodeRunInfo,
  type RunStatusEvent,
} from "@twistedflow/core";

/** Names the flow an engine event belongs to. */
interface FlowRef {
  projectPath: string;
  flowId: string;
}

const store = new RunInfoStore();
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

/** Forget the last run of a flow, e.g. because the flow was deleted. */
export function clearRunInfo(projectPath: string, flowId: string) {
  store.clear(flowRunKey(projectPath, flowId));
  notify();
}

/** Start collecting. Call once, from the app root. */
export async function listenForRunInfo(): Promise<UnlistenFn> {
  const unlisteners = await Promise.all([
    // `startedAt` is on the backend's clock, like the times in status events.
    listen<FlowRef & { startedAt: number }>("flow:started", (e) => {
      const { projectPath, flowId, startedAt } = e.payload;
      store.start(flowRunKey(projectPath, flowId), startedAt);
      notify();
    }),
    listen<FlowRef & RunStatusEvent & { nodeId: string }>("flow:status", (e) => {
      const { projectPath, flowId, nodeId, ...event } = e.payload;
      if (store.apply(flowRunKey(projectPath, flowId), nodeId, event)) notify();
    }),
  ]);
  return () => {
    for (const unlisten of unlisteners) unlisten();
  };
}

export function useNodeRunInfo(
  projectPath: string | null,
  flowId: string | null,
  nodeId: string | undefined,
): NodeRunInfo | undefined {
  const getSnapshot = useCallback(
    () =>
      projectPath && flowId && nodeId
        ? store.get(flowRunKey(projectPath, flowId), nodeId)
        : undefined,
    [projectPath, flowId, nodeId],
  );
  return useSyncExternalStore(subscribe, getSnapshot);
}
