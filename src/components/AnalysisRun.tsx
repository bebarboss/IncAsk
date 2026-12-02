// Analysis runs (SPEC_v2 §4.2): one place that starts `run_analysis`, follows
// `analysis://progress`, offers ยกเลิก, and tells the views to reload when it ends.
import { useCallback, useEffect, useState } from "react";
import { Loader2, X } from "lucide-react";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { AnalysisRunOutcome, AnalysisRunProgress } from "../lib/types";
import { useApp } from "../state";

/** fired on window when a run ends (any status) so views can reload tables */
export const ANALYSIS_DONE_EVENT = "incask:analysis-done";

let running = false;

/** Start a run; resolves with the outcome, or null when it failed to start / another is running. */
export function useAnalysisRun() {
  const app = useApp();
  return useCallback(
    async (tableId: string, newRowsOnly: boolean): Promise<AnalysisRunOutcome | null> => {
      if (running) {
        app.toast(th.analysisRunBusy);
        return null;
      }
      running = true;
      try {
        const out = await api.runAnalysis(tableId, newRowsOnly);
        if (out.session) app.noteSession(out.session);
        const msg = out.message || th.chatAnalysisDone;
        app.toast(out.saved ? `${msg} · ${th.analysisRunSaved}` : msg);
        return out;
      } catch (e) {
        app.toast(errMsg(e));
        return null;
      } finally {
        running = false;
        window.dispatchEvent(new CustomEvent(ANALYSIS_DONE_EVENT));
      }
    },
    [app],
  );
}

/** Floating strip while a run is in progress: n / N, bar, ยกเลิก. */
export function AnalysisRunBar() {
  const [p, setP] = useState<AnalysisRunProgress | null>(null);
  const [stopping, setStopping] = useState(false);

  useEffect(() => {
    let off: (() => void) | undefined;
    let alive = true;
    void api
      .on("analysis://progress", (prog) => {
        if (prog.status === "running") {
          setP(prog);
        } else {
          setP(null);
          setStopping(false);
        }
      })
      .then((u) => {
        if (alive) off = u;
        else u();
      });
    return () => {
      alive = false;
      off?.();
    };
  }, []);

  if (!p) return null;
  const pct = p.total > 0 ? Math.min(100, Math.round((p.done / p.total) * 100)) : 0;
  return (
    <div className="analysis-run-bar" role="status" aria-live="polite">
      <Loader2 size={16} strokeWidth={1.8} className="spin" aria-hidden />
      <span className="analysis-run-text">
        {stopping ? th.analysisRunStopping : th.analysisRunProgress(p.done, p.total)}
      </span>
      <div className="analysis-run-track" aria-hidden>
        <div className="analysis-run-fill" style={{ width: `${pct}%` }} />
      </div>
      <button
        type="button"
        className="btn"
        disabled={stopping}
        onClick={() => {
          setStopping(true);
          void api.cancelAnalysis();
        }}
      >
        <X size={14} strokeWidth={1.8} />
        {th.analysisRunCancel}
      </button>
    </div>
  );
}
