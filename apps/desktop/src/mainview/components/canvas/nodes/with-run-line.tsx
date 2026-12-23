/**
 * Adds the "120 ms" / "25× · 2 failed" line under a node. Applied to every
 * executable node type where the canvas builds its `nodeTypes`, so node
 * components don't need to know about it.
 */

import type { ComponentType } from "react";
import type { NodeProps } from "@xyflow/react";
import clsx from "clsx";
import { runLine } from "@twistedflow/core";
import s from "./node.module.css";
import { useFlowExec } from "../../../lib/exec-context";
import { useNodeRunInfo } from "../../../lib/run-info-store";

function RunLine({ nodeId }: { nodeId: string }) {
  const { projectPath, flowFilename } = useFlowExec();
  const info = useNodeRunInfo(projectPath, flowFilename, nodeId);
  if (!info) return null;
  return (
    <div className={clsx(s.runLine, info.failed > 0 && s.runLineFailed)}>{runLine(info)}</div>
  );
}

export function withRunLine(Component: ComponentType<NodeProps>): ComponentType<NodeProps> {
  return function NodeWithRunLine(props: NodeProps) {
    return (
      <>
        <Component {...props} />
        <RunLine nodeId={props.id} />
      </>
    );
  };
}
