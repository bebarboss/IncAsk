import { useCallback, useEffect, useState } from "react";
import {
  BarChart3,
  ChevronLeft,
  ChevronRight,
  LayoutGrid,
  LineChart,
  Maximize2,
  Monitor,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightClose,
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
import { docUndo } from "../components/UndoStack";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { ReportPage, ReportVisual, ReportVisualType } from "../lib/types";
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
  const [zoom, setZoom] = useState(1);
  const [err, setErr] = useState<string | null>(null);

  const activePage = pages.find((p) => p.id === pageId) ?? pages[0];
  const activeVisual = visuals.find((v) => v.id === selected) ?? visuals[0];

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
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isPresent, setPresent]);

  const addVisual = async (type: ReportVisualType) => {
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

  const renderVisualBody = (v: ReportVisual) => {
    if (v.type === "card") {
      const val = (v.formatJson.value as string) ?? "—";
      return <div className="vis-card-value">{val}</div>;
    }
    if (v.type === "pivot") {
      return (
        <table className="vis-mini-pivot">
          <tbody>
            <tr><th>Internet</th><td>412</td><td className="heat">201</td></tr>
            <tr><th>IPTV</th><td>188</td><td className="heat mid">71</td></tr>
            <tr><th>Mobile</th><td>256</td><td className="heat low">84</td></tr>
          </tbody>
        </table>
      );
    }
    if (v.type === "donut") {
      return <div className="vis-donut" aria-hidden />;
    }
    if (v.type === "table") {
      return <p className="muted">{th.visualTablePreview}</p>;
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
              return (
                <article
                  key={v.id}
                  className={`report-visual ${selected === v.id ? "selected" : ""}`}
                  style={{ left: v.x, top: v.y, width: v.w, height: v.h }}
                  onClick={() => editMode && setSelected(v.id)}
                  onKeyDown={(e) => e.key === "Enter" && editMode && setSelected(v.id)}
                  role="button"
                  tabIndex={editMode ? 0 : -1}
                >
                  <header>
                    <Icon size={16} strokeWidth={1.8} aria-hidden />
                    <span>{v.title}</span>
                  </header>
                  <div className="report-visual-body">{renderVisualBody(v)}</div>
                </article>
              );
            })}
          </div>
        </div>
      </div>

      {!isPresent && (
        <aside className={`report-right-panel${inspectorOpen ? "" : " collapsed"}`}>
          {inspectorOpen ? (
            <>
              <div className="report-pages-head">
                <h2>{th.reportInspector}</h2>
                <button
                  type="button"
                  className="icon-btn"
                  aria-label={th.reportCollapseInspector}
                  aria-expanded={true}
                  onClick={() => setInspectorOpen(false)}
                >
                  <PanelRightClose size={18} strokeWidth={1.8} />
                </button>
              </div>
              <div className="report-tabs" role="tablist">
                {(
                  [
                    ["visual", th.reportTabVisual],
                    ["data", th.reportTabData],
                    ["detail", th.reportTabDetail],
                  ] as const
                ).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    role="tab"
                    aria-selected={rightTab === id}
                    className={rightTab === id ? "selected" : undefined}
                    onClick={() => setRightTab(id)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <div className="report-panel-body">
                {rightTab === "visual" && activeVisual && (
                  <>
                    <p className="report-panel-label">{th.visualType}</p>
                    <p>{th.visualTypes[activeVisual.type]}</p>
                    <p className="report-panel-label">{th.visualTitle}</p>
                    <p>{activeVisual.title}</p>
                    <p className="report-panel-label">{th.visualPosition}</p>
                    <p className="mono muted">
                      x={activeVisual.x} y={activeVisual.y} · {activeVisual.w}×{activeVisual.h}
                    </p>
                  </>
                )}
                {rightTab === "data" && activeVisual && (
                  Object.keys(activeVisual.fieldsJson ?? {}).length === 0
                    ? <p className="muted">{th.reportNoVisual}</p>
                    : (
                      <ul className="report-kv">
                        {Object.entries(activeVisual.fieldsJson).map(([k, v]) => (
                          <li key={k}><span className="muted">{k}</span><span>{typeof v === "string" ? v : JSON.stringify(v)}</span></li>
                        ))}
                      </ul>
                    )
                )}
                {rightTab === "detail" && activeVisual && (
                  Object.keys(activeVisual.formatJson ?? {}).length === 0
                    ? <p className="muted">—</p>
                    : (
                      <ul className="report-kv">
                        {Object.entries(activeVisual.formatJson).map(([k, v]) => (
                          <li key={k}><span className="muted">{k}</span><span>{typeof v === "string" || typeof v === "number" ? String(v) : JSON.stringify(v)}</span></li>
                        ))}
                      </ul>
                    )
                )}
                {!activeVisual && <p className="muted">{th.reportNoVisual}</p>}
              </div>
            </>
          ) : (
            <button
              type="button"
              className="report-rail-btn"
              aria-label={th.reportExpandInspector}
              aria-expanded={false}
              title={th.reportInspector}
              onClick={() => setInspectorOpen(true)}
            >
              <ChevronLeft size={14} strokeWidth={1.8} aria-hidden />
              <PanelRightOpen size={18} strokeWidth={1.8} />
            </button>
          )}
        </aside>
      )}

      {!isPresent && <AgentChat scope="report" />}
    </div>
  );
}