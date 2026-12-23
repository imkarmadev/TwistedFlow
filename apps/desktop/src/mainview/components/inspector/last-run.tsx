/** The inspector's "Last Run" section, shared by all executable nodes. */

import { useMemo } from "react";
import { formatDuration, previewValue, runCounter, type NodeRunInfo } from "@twistedflow/core";
import s from "./inspector-panel.module.css";

interface LastRunProps {
  info: NodeRunInfo | undefined;
  /** Shows only status, timing and inputs, for nodes that render their
      output and error themselves. */
  hideOutcome?: boolean;
}

const STATUS_CLASS = { running: s.statusRunning, ok: s.statusOk, error: s.statusErr };

export function LastRun({ info, hideOutcome = false }: LastRunProps) {
  if (!info) {
    return (
      <div className={s.responseSection}>
        <span className={s.label}>Last Run</span>
        <div className={s.subtleHint}>Run the flow to see results here.</div>
      </div>
    );
  }

  const { latest, lastError } = info;
  const counter = runCounter(info);
  const hasInputs = latest.inputs && Object.keys(latest.inputs).length > 0;

  return (
    <div className={s.responseSection}>
      <div className={s.responseHeader}>
        <span className={s.label}>Last Run</span>
        <span className={STATUS_CLASS[latest.status]}>{latest.status}</span>
      </div>
      <div className={s.runMeta}>
        <span>Started {new Date(latest.startedAt).toLocaleTimeString()}</span>
        {latest.durationMs !== undefined && <span>{formatDuration(latest.durationMs)}</span>}
      </div>
      {counter && <div className={s.runMeta}>{counter}</div>}

      {hasInputs && <LabelledValue label="Inputs" value={latest.inputs} />}
      {!hideOutcome && latest.status === "ok" && latest.output !== undefined && (
        <LabelledValue label="Output" value={latest.output} />
      )}
      {!hideOutcome && lastError && (
        <>
          <span className={s.label}>
            {lastError.runId === latest.runId ? "Error" : "Last error (earlier execution)"}
          </span>
          <pre className={`${s.responseBody} ${s.errorBody}`}>{lastError.message}</pre>
        </>
      )}
    </div>
  );
}

function LabelledValue({ label, value }: { label: string; value: unknown }) {
  return (
    <>
      <span className={s.label}>{label}</span>
      <ValuePreview value={value} />
    </>
  );
}

/** A value as JSON, shortened on screen when it is large. */
export function ValuePreview({ value }: { value: unknown }) {
  const { text, hidden } = useMemo(() => previewValue(value), [value]);
  return (
    <>
      <pre className={s.responseBody}>{text}</pre>
      {hidden > 0 && (
        <div className={s.subtleHint}>… shortened, {hidden.toLocaleString()} more characters</div>
      )}
    </>
  );
}
