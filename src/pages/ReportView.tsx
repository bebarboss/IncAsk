import type React from "react";
import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import {
  ChevronsLeft,
  ChevronsRight,
  BarChart3,
  ChevronRight,
  LayoutGrid,
  LineChart,
  Maximize2,
  Monitor,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightOpen,
  Pencil,
  PieChart,
  Plus,
  SlidersHorizontal,
  Square,
  Table2,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { AgentChat } from "../components/AgentChat";
import { mockDrillFromPivotCell, ReportInspector } from "../components/ReportInspector";
import { ReportChartVisual, ReportPivotVisual, ReportSlicerVisual } from "../components/ReportPivotVisual";
import { docUndo } from "../components/UndoStack";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { PivotFilterV2, ReportDrillInfo, ReportPage, ReportVisual, ReportVisualPatch, ReportVisualType } from "../lib/types";
import { useApp } from "../state";

const VISUAL_ICONS: Record<ReportVisualType, typeof Table2> = {
  pivot: LayoutGrid,
  table: Table2,
  bar: BarChart3,
  stacked_bar: BarChart3,
  line: LineChart,
  donut: PieChart,
  card: Square,
  slicer: SlidersHorizontal,
};

const MIN_W = 120;
const MIN_H = 80;

function clamp(n: number, lo: number, hi: number) {
  return Math.min(hi, Math.max(lo, n));
}

interface Props {
  present?: boolean;
  onPresentChange?: (v: boolean) => void;
}

export default function ReportView({ present, onPresentChange }: Props) {
  const app = useApp();
  const isPresent = present ?? app.fullscreen;
  const setPresent = onPresentChange ?? app.setFullscreen;

  const [pages, setPages] = useState<ReportPage[]>([]);
  const [pageId, setPageId] = useState<string | null>(null);
  const [visuals, setVisuals] = useState<ReportVisual[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [editMode, setEditMode] = useState(true);
  const [rightTab, setRightTab] = useState<"visual" | "data" | "detail">("visual");
  const [pagesOpen, setPagesOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [dataPaneOpen, setDataPaneOpen] = useState(true);
  const [zoom, setZoom] = useState(1);
  const [err, setErr] = useState<string | null>(null);
  const [drill, setDrill] = useState<ReportDrillInfo | null>(null);
  /** Slicer visual id → selected values (empty = all). Applied as cross-filters to other visuals. */
  const [slicerSel, setSlicerSel] = useState<Record<string, string[]>>({});
  /** Live x/y/w/h while dragging — avoids waiting on API each pointermove. */
  const [draft, setDraft] = useState<Record<string, { x: number; y: number; w: number; h: number }>>({});
  const dragCleanup = useRef<(() => void) | null>(null);
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;

  const activePage = pages.find((p) => p.id === pageId) ?? pages[0];
  const activeVisual = visuals.find((v) => v.id === selected) ?? visuals[0];
  const pageW = activePage?.width ?? 1280;
  const pageH = activePage?.height ?? 720;

  const crossFilters: PivotFilterV2[] = [];
  for (const v of visuals) {
    if (v.type !== "slicer") continue;
    const field = typeof v.fieldsJson.field === "string" ? v.fieldsJson.field : "";
    const table = typeof v.fieldsJson.table === "string" ? v.fieldsJson.table : "";
    const values = slicerSel[v.id] ?? [];
    if (!field || !values.length) continue;
    crossFilters.push({ column: field, tableId: table || undefined, values });
  }

  useEffect(() => () => dragCleanup.current?.(), []);

  const loadPages = useCallback(async () => {
    try {
      const ps = await api.listReportPages();
      setPages(ps);
      setPageId((cur) => (cur && ps.some((p) => p.id === cur) ? cur : ps[0]?.id ?? null));
    } catch (e) {
      setErr(errMsg(e));
    }
  }, []);

  const loadVisuals = useCallback(async (pid: string) => {
    try {
      const vs = await api.listVisuals(pid);
      setVisuals(vs);
      setSelected((cur) => (cur && vs.some((v) => v.id === cur) ? cur : vs[0]?.id ?? null));
    } catch (e) {
      setErr(errMsg(e));
    }
  }, []);

  useEffect(() => {
    void loadPages();
  }, [loadPages]);

  useEffect(() => {
    if (pageId) void loadVisuals(pageId);
  }, [pageId, loadVisuals]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F11") {
        e.preventDefault();
        setPresent(!isPresent);
      }
      if (e.key === "Escape" && isPresent) {
        e.preventDefault();
        setPresent(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isPresent, setPresent]);

  const addVisual = async (type: ReportVisualType, fieldsJson?: Record<string, unknown>) => {
    if (!pageId) return;
    try {
      const vis = await api.createVisual({
        pageId,
        type,
        title: th.visualTypes[type],
        x: 40 + visuals.length * 24,
        y: 40 + visuals.length * 20,
        w: type === "card" ? 200 : type === "slicer" ? 180 : 400,
        h: type === "card" ? 120 : type === "slicer" ? 260 : 280,
        ...(fieldsJson ? { fieldsJson } : {}),
      });
      const pid = pageId;
      await loadVisuals(pid);
      setSelected(vis.id);
      void app.markDirty();
      docUndo.push({
        label: `${th.reportAddVisual} ${th.visualTypes[type]}`,
        undo: async () => {
          await api.deleteVisual(vis.id);
          await loadVisuals(pid);
          void app.markDirty();
        },
        redo: async () => {
          const again = await api.createVisual({
            pageId: pid,
            type,
            title: th.visualTypes[type],
            x: vis.x,
            y: vis.y,
            w: vis.w,
            h: vis.h,
            ...(fieldsJson ? { fieldsJson } : {}),
          });
          await loadVisuals(pid);
          setSelected(again.id);
          void app.markDirty();
        },
      });
    } catch (e) {
      app.toast(errMsg(e));
    }
  };

  const addPage = async () => {
    try {
      const pg = await api.createPage(`หน้า ${pages.length + 1}`);
      await loadPages();
      setPageId(pg.id);
      void app.markDirty();
    } catch (e) {
      app.toast(errMsg(e));
    }
  };

  const enterPresent = () => {
    setEditMode(false);
    setPresent(true);
  };

  function trackPointer(move: (ev: PointerEvent) => void, up: (ev: PointerEvent) => void) {
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      if (dragCleanup.current === stop) dragCleanup.current = null;
    };
    const end = (ev: PointerEvent) => {
      stop();
      up(ev);
    };
    dragCleanup.current = stop;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
  }

  function commitGeom(v: ReportVisual, next: { x: number; y: number; w: number; h: number }, label: string) {
    const rounded = {
      x: Math.round(next.x),
      y: Math.round(next.y),
      w: Math.round(next.w),
      h: Math.round(next.h),
    };
    const prev = { x: v.x, y: v.y, w: v.w, h: v.h };
    setDraft((d) => {
      if (!(v.id in d)) return d;
      const n = { ...d };
      delete n[v.id];
      return n;
    });
    if (prev.x === rounded.x && prev.y === rounded.y && prev.w === rounded.w && prev.h === rounded.h) return;
    setVisuals((list) => list.map((item) => (item.id === v.id ? { ...item, ...rounded } : item)));
    const pid = pageId;
    api.updateVisual(v.id, rounded).then(() => {
      void app.markDirty();
      if (!pid) return;
      docUndo.push({
        label,
        undo: async () => {
          await api.updateVisual(v.id, prev);
          await loadVisuals(pid);
          void app.markDirty();
        },
        redo: async () => {
          await api.updateVisual(v.id, rounded);
          await loadVisuals(pid);
          void app.markDirty();
        },
      });
    }).catch((e) => {
      setVisuals((list) => list.map((item) => (item.id === v.id ? { ...item, ...prev } : item)));
      app.toast(errMsg(e));
    });
  }

  async function patchVisual(patch: ReportVisualPatch) {
    if (!activeVisual || !pageId) return;
    const id = activeVisual.id;
    const before = { ...activeVisual };
    try {
      const saved = await api.updateVisual(id, patch);
      setVisuals((list) => list.map((item) => (item.id === id ? saved : item)));
      void app.markDirty();
      docUndo.push({
        label: th.reportInspector,
        undo: async () => {
          await api.updateVisual(id, {
            title: before.title,
            type: before.type,
            fieldsJson: before.fieldsJson,
            formatJson: before.formatJson,
            x: before.x,
            y: before.y,
            w: before.w,
            h: before.h,
          });
          await loadVisuals(pageId);
          void app.markDirty();
        },
        redo: async () => {
          await api.updateVisual(id, patch);
          await loadVisuals(pageId);
          void app.markDirty();
        },
      });
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  function startMove(e: ReactPointerEvent, v: ReportVisual) {
    if (!editMode || isPresent || e.button !== 0) return;
    if ((e.target as HTMLElement).closest(".report-resize, button, a, input, select, textarea, label")) return;
    e.preventDefault();
    e.stopPropagation();
    setSelected(v.id);
    const sx = e.clientX;
    const sy = e.clientY;
    const box = draft[v.id] ?? { x: v.x, y: v.y, w: v.w, h: v.h };
    trackPointer(
      (ev) => {
        const z = zoomRef.current || 1;
        const x = clamp(box.x + (ev.clientX - sx) / z, 0, Math.max(0, pageW - box.w));
        const y = clamp(box.y + (ev.clientY - sy) / z, 0, Math.max(0, pageH - box.h));
        setDraft((d) => ({ ...d, [v.id]: { ...box, x, y } }));
      },
      (ev) => {
        const z = zoomRef.current || 1;
        const x = clamp(box.x + (ev.clientX - sx) / z, 0, Math.max(0, pageW - box.w));
        const y = clamp(box.y + (ev.clientY - sy) / z, 0, Math.max(0, pageH - box.h));
        commitGeom(v, { ...box, x, y }, th.reportMoveVisual);
      },
    );
  }

  function startResize(e: ReactPointerEvent, v: ReportVisual) {
    if (!editMode || isPresent || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    setSelected(v.id);
    const sx = e.clientX;
    const sy = e.clientY;
    const box = draft[v.id] ?? { x: v.x, y: v.y, w: v.w, h: v.h };
    trackPointer(
      (ev) => {
        const z = zoomRef.current || 1;
        const w = clamp(box.w + (ev.clientX - sx) / z, MIN_W, Math.max(MIN_W, pageW - box.x));
        const h = clamp(box.h + (ev.clientY - sy) / z, MIN_H, Math.max(MIN_H, pageH - box.y));
        setDraft((d) => ({ ...d, [v.id]: { ...box, w, h } }));
      },
      (ev) => {
        const z = zoomRef.current || 1;
        const w = clamp(box.w + (ev.clientX - sx) / z, MIN_W, Math.max(MIN_W, pageW - box.x));
        const h = clamp(box.h + (ev.clientY - sy) / z, MIN_H, Math.max(MIN_H, pageH - box.y));
        commitGeom(v, { ...box, w, h }, th.reportResizeVisual);
      },
    );
  }

  const openDrill = (label: string, count: number) => {
    setDrill(mockDrillFromPivotCell(label, count));
    setRightTab("detail");
    setInspectorOpen(true);
  };

  const renderVisualBody = (v: ReportVisual) => {
    if (v.type === "pivot") {
      return <ReportPivotVisual visual={v} crossFilters={crossFilters} onCell={openDrill} />;
    }
    if (v.type === "card" || v.type === "bar" || v.type === "stacked_bar" || v.type === "line" || v.type === "donut") {
      return <ReportChartVisual visual={v} crossFilters={crossFilters} onSlice={openDrill} />;
    }
    if (v.type === "table") {
      const cols = Array.isArray(v.fieldsJson.columns) ? (v.fieldsJson.columns as string[]) : [];
      return cols.length
        ? <p className="muted">{cols.join(" · ")}</p>
        : <p className="muted">{th.visualTablePreview}</p>;
    }
    if (v.type === "slicer") {
      return (
        <ReportSlicerVisual
          visual={v}
          selected={slicerSel[v.id] ?? []}
          onChange={(vals) => setSlicerSel((prev) => ({ ...prev, [v.id]: vals }))}
        />
      );
    }
    return <p className="muted">{th.visualTypes[v.type]}</p>;
  };

  return (
    <div className={`doc-view report-view ${isPresent ? "present" : ""} ${editMode ? "edit" : "view"} ${pagesOpen ? "" : "pages-collapsed"} ${inspectorOpen ? "" : "inspector-collapsed"}`.trim()}>
      {!isPresent && (
        <aside className={`report-pages-panel${pagesOpen ? "" : " collapsed"}`}>
          {pagesOpen ? (
            <>
              <div className="report-pages-head">
                <h2>{th.reportPages}</h2>
                <div className="report-panel-actions">
                  <button type="button" className="icon-btn" aria-label={th.reportAddPage} onClick={() => void addPage()}>
                    <Plus size={18} strokeWidth={1.8} />
                  </button>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={th.reportCollapsePages}
                    aria-expanded={true}
                    onClick={() => setPagesOpen(false)}
                  >
                    <PanelLeftClose size={18} strokeWidth={1.8} />
                  </button>
                </div>
              </div>
              <ul className="report-pages-list">
                {pages.map((p) => (
                  <li key={p.id}>
                    <button
                      type="button"
                      className={pageId === p.id ? "selected" : undefined}
                      onClick={() => setPageId(p.id)}
                    >
                      {p.name}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          ) : (
            <button
              type="button"
              className="report-rail-btn"
              aria-label={th.reportExpandPages}
              aria-expanded={false}
              title={th.reportPages}
              onClick={() => setPagesOpen(true)}
            >
              <PanelLeftOpen size={18} strokeWidth={1.8} />
              <ChevronRight size={14} strokeWidth={1.8} aria-hidden />
            </button>
          )}
        </aside>
      )}

      <div className="report-center">
        {!isPresent && (
          <header className="report-toolbar">
            <div className="report-toolbar-modes">
              {!pagesOpen && (
                <button
                  type="button"
                  className="icon-btn bordered"
                  aria-label={th.reportExpandPages}
                  onClick={() => setPagesOpen(true)}
                >
                  <PanelLeftOpen size={18} strokeWidth={1.8} />
                </button>
              )}
              <button
                type="button"
                className={`btn ${editMode ? "btn-primary" : ""}`}
                onClick={() => setEditMode(true)}
              >
                <Pencil size={16} strokeWidth={1.8} aria-hidden />
                {th.reportEdit}
              </button>
              <button
                type="button"
                className={`btn ${!editMode && !isPresent ? "btn-primary" : ""}`}
                onClick={enterPresent}
                title="F11"
              >
                <Monitor size={16} strokeWidth={1.8} aria-hidden />
                {th.reportPresent}
              </button>
            </div>
            <div className="report-toolbar-add">
              <span className="muted">{th.reportAddVisual}</span>
              {(["pivot", "bar", "card", "slicer"] as const).map((t) => {
                const Icon = VISUAL_ICONS[t];
                return (
                  <button
                    key={t}
                    type="button"
                    className="btn"
                    disabled={!editMode}
                    aria-label={`${th.reportAddVisual} ${th.visualTypes[t]}`}
                    title={th.visualTypes[t]}
                    onClick={() => void addVisual(t)}
                  >
                    <Plus size={14} strokeWidth={1.8} aria-hidden />
                    <Icon size={14} strokeWidth={1.8} aria-hidden />
                    <span>{th.visualTypes[t]}</span>
                  </button>
                );
              })}
            </div>
            <div className="report-toolbar-zoom">
              <button type="button" className="icon-btn" aria-label={th.zoomOut} onClick={() => setZoom((z) => Math.max(0.5, z - 0.1))}>
                <ZoomOut size={18} strokeWidth={1.8} />
              </button>
              <span className="mono">{Math.round(zoom * 100)}%</span>
              <button type="button" className="icon-btn" aria-label={th.zoomIn} onClick={() => setZoom((z) => Math.min(1.5, z + 0.1))}>
                <ZoomIn size={18} strokeWidth={1.8} />
              </button>
              <button type="button" className="btn" onClick={enterPresent} aria-label={th.reportPresent} title="F11">
                <Maximize2 size={16} strokeWidth={1.8} aria-hidden />
                F11
              </button>
              {!inspectorOpen && (
                <button
                  type="button"
                  className="icon-btn bordered"
                  aria-label={th.reportExpandInspector}
                  onClick={() => setInspectorOpen(true)}
                >
                  <PanelRightOpen size={18} strokeWidth={1.8} />
                </button>
              )}
            </div>
          </header>
        )}

        {err && !isPresent && <div className="banner err">{err}</div>}

        <div className="canvas-surface report-canvas" style={{ zoom }}>
          <div
            className="report-page-canvas"
            style={{
              width: activePage?.width ?? 1280,
              height: activePage?.height ?? 720,
            }}
          >
            {visuals.map((v) => {
              const Icon = VISUAL_ICONS[v.type];
              const box = draft[v.id] ?? { x: v.x, y: v.y, w: v.w, h: v.h };
              const dragging = !!draft[v.id];
              return (
                <article
                  key={v.id}
                  className={`report-visual${selected === v.id ? " selected" : ""}${editMode && !isPresent ? " editable" : ""}${dragging ? " dragging" : ""}`}
                  style={{ left: box.x, top: box.y, width: box.w, height: box.h }}
                  onClick={() => editMode && setSelected(v.id)}
                  onPointerDown={(e) => startMove(e, v)}
                  onKeyDown={(e) => e.key === "Enter" && editMode && setSelected(v.id)}
                  role="button"
                  tabIndex={editMode ? 0 : -1}
                  aria-grabbed={dragging || undefined}
                >
                  <header>
                    <Icon size={16} strokeWidth={1.8} aria-hidden />
                    <span>{v.title}</span>
                  </header>
                  <div className="report-visual-body">{renderVisualBody(v)}</div>
                  {editMode && !isPresent && (
                    <span
                      className="report-resize"
                      aria-label={th.reportResizeVisual}
                      onPointerDown={(e) => startResize(e, v)}
                    />
                  )}
                </article>
              );
            })}
          </div>
        </div>
      </div>

      {!isPresent && (
        <div className="report-side-panes">
          <ReportPane
            title={th.reportPaneBuild}
            open={inspectorOpen}
            onToggle={setInspectorOpen}
          >
            <ReportInspector
              pane="build"
              visual={activeVisual ?? null}
              tab={rightTab === "data" ? "visual" : rightTab}
              onTab={setRightTab}
              drill={drill}
              onClearDrill={() => setDrill(null)}
              onPatch={patchVisual}
              onCreateType={(t, f) => void addVisual(t, f)}
              onOpenData={() => app.setView("data")}
            />
          </ReportPane>
          <ReportPane
            title={th.reportPaneData}
            open={dataPaneOpen}
            onToggle={setDataPaneOpen}
          >
            <ReportInspector
              pane="data"
              visual={activeVisual ?? null}
              tab="data"
              onTab={setRightTab}
              drill={drill}
              onClearDrill={() => setDrill(null)}
              onPatch={patchVisual}
              onCreateType={(t, f) => void addVisual(t, f)}
              onOpenData={() => app.setView("data")}
            />
          </ReportPane>
        </div>
      )}

      {!isPresent && <AgentChat scope="report" />}
    </div>
  );
}

/** One Power BI-style side pane: title + » to fold it into a thin strip (« opens it again). */
function ReportPane({ title, open, onToggle, children }: { title: string; open: boolean; onToggle: (open: boolean) => void; children: React.ReactNode }) {
  if (!open) {
    return (
      <aside className="report-pane collapsed">
        <button type="button" className="report-pane-strip" aria-expanded={false} aria-label={`${th.reportPaneOpen} ${title}`} title={title} onClick={() => onToggle(true)}>
          <ChevronsLeft size={16} strokeWidth={1.8} aria-hidden />
          <span className="report-pane-vtitle">{title}</span>
        </button>
      </aside>
    );
  }
  return (
    <aside className="report-pane">
      <div className="report-pane-head">
        <h2>{title}</h2>
        <button type="button" className="icon-btn" aria-expanded={true} aria-label={`${th.reportPaneClose} ${title}`} title={th.reportPaneClose} onClick={() => onToggle(false)}>
          <ChevronsRight size={16} strokeWidth={1.8} />
        </button>
      </div>
      {children}
    </aside>
  );
}
