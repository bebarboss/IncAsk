import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, ChevronUp, ChevronsDown, Import, Maximize2, Minus, Plus, Sparkles } from "lucide-react";
import { AgentChat } from "../components/AgentChat";
import { ANALYSIS_DONE_EVENT, useAnalysisRun } from "../components/AnalysisRun";
import { AnalysisSettingsDialog } from "../components/AnalysisSettingsDialog";
import { ConfirmDialog, Modal } from "../components/ui";
import { docUndo } from "../components/UndoStack";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { ModelRelationship, ModelTable, RowBatchResult, TableFilePreview, TableKind } from "../lib/types";
import { useApp } from "../state";

const FILE_FILTER = [{ name: "Excel / CSV", extensions: ["xlsx", "xls", "xlsm", "csv"] }];
const BOX_W = 280;
const WORLD = 8000;
const BOX_MAX = 7600;

type Pt = { x: number; y: number };
type ImportDraft = {
  path: string;
  preview: TableFilePreview;
  name: string;
  nameDirty: boolean;
  kind: "imported" | "reference";
  key: string;
  columns: { name: string; type: string }[];
  askMatch: boolean;
  busy: boolean;
  error: string | null;
};

function clampZoom(z: number) {
  return Math.min(2, Math.max(0.25, z));
}
function clampBox(n: number) {
  return Math.min(BOX_MAX, Math.max(0, n));
}
function anchorKey(tableId: string, col: string) {
  return JSON.stringify([tableId, col]);
}
function parseAnchor(raw: string): [string, string] | null {
  try {
    const v = JSON.parse(raw) as unknown;
    if (Array.isArray(v) && typeof v[0] === "string" && typeof v[1] === "string") return [v[0], v[1]];
  } catch { /* not an anchor */ }
  return null;
}
function kindLabel(kind: TableKind) {
  if (kind === "reference") return th.modelKindReference;
  if (kind === "analysis") return th.modelKindAnalysis;
  return th.modelKindImported;
}
function cardLabel(cardinality: string) {
  if (cardinality === "one_to_one") return th.modelCardOneOne;
  if (cardinality === "one_to_many") return th.modelCardOneMany;
  if (cardinality === "many_to_one") return th.modelCardManyOne;
  return cardinality;
}
function relText(rel: ModelRelationship) {
  const pct = rel.matchRate == null ? "—" : `${Math.round(rel.matchRate * 100 + 1e-9)}%`;
  return `${cardLabel(rel.cardinality)} · ${th.modelMatched} ${pct}`;
}
function batchSummary(b: RowBatchResult) {
  return `${b.table.name}: ${th.modelRowsNew} ${b.rowsNew.toLocaleString("th-TH")}, ${th.modelRowsDup} ${b.rowsDuplicate.toLocaleString("th-TH")}, ${th.modelRowsBad} ${b.rowsInvalid.toLocaleString("th-TH")}`;
}
function curve(a: Pt, b: Pt) {
  const dx = Math.max(48, Math.abs(b.x - a.x) / 2);
  const dir = b.x >= a.x ? 1 : -1;
  return `M ${a.x} ${a.y} C ${a.x + dx * dir} ${a.y}, ${b.x - dx * dir} ${b.y}, ${b.x} ${b.y}`;
}
/** Exit/enter at left or right edge of the column row (centers look detached inside the card). */
function edgePoint(center: Pt, toward: Pt): Pt {
  return {
    x: toward.x >= center.x ? center.x + BOX_W / 2 : center.x - BOX_W / 2,
    y: center.y,
  };
}
function boxHeight(t: ModelTable) {
  if (t.collapsed) return 56;
  const cols = t.columns?.length ?? 0;
  // Column list is capped in CSS (max-height: 220px) — fit() should match visible box.
  const body = Math.min(6 + cols * 32, 220);
  return 48 + body + (t.pendingRows > 0 ? 40 : 0);
}

type Geom = { cols: Record<string, Pt>; boxes: Record<string, Pt> };

function geomEqual(a: Geom, b: Geom) {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** Shift a resting geom by live draft positions (no DOM read while dragging). */
function offsetGeom(base: Geom, tables: ModelTable[], draft: Record<string, Pt>): Geom {
  if (Object.keys(draft).length === 0) return base;
  const dx: Record<string, number> = {};
  const dy: Record<string, number> = {};
  for (const t of tables) {
    const d = draft[t.id];
    if (!d) continue;
    dx[t.id] = d.x - t.boxX;
    dy[t.id] = d.y - t.boxY;
  }
  if (Object.keys(dx).length === 0) return base;
  const cols: Record<string, Pt> = {};
  const boxes: Record<string, Pt> = {};
  for (const [id, p] of Object.entries(base.boxes)) {
    boxes[id] = { x: p.x + (dx[id] ?? 0), y: p.y + (dy[id] ?? 0) };
  }
  for (const [key, p] of Object.entries(base.cols)) {
    let tid = "";
    try {
      const v = JSON.parse(key) as unknown;
      if (Array.isArray(v) && typeof v[0] === "string") tid = v[0];
    } catch { /* ignore */ }
    cols[key] = { x: p.x + (dx[tid] ?? 0), y: p.y + (dy[tid] ?? 0) };
  }
  return { cols, boxes };
}

function measureWorldGeom(world: HTMLElement, zoom: number): Geom {
  const base = world.getBoundingClientRect();
  const z = zoom || 1;
  const point = (r: DOMRect): Pt => ({
    x: Math.round(((r.left + r.width / 2 - base.left) / z) * 2) / 2,
    y: Math.round(((r.top + r.height / 2 - base.top) / z) * 2) / 2,
  });
  const cols: Record<string, Pt> = {};
  const boxes: Record<string, Pt> = {};
  world.querySelectorAll<HTMLElement>("[data-box]").forEach((el) => {
    const id = el.dataset.box;
    if (id) boxes[id] = point(el.getBoundingClientRect());
  });
  world.querySelectorAll<HTMLElement>("[data-anchor]").forEach((el) => {
    const key = el.dataset.anchor;
    if (!key) return;
    const r = el.getBoundingClientRect();
    // Skip scrolled-out / zero-size rows — keeps endpoints on visible cells.
    if (r.width < 1 || r.height < 1) return;
    const p = point(r);
    // A row scrolled out of its box's column list pins the line to the list's top/bottom edge
    // (it used to follow the hidden row outside the box).
    const list = el.closest(".model-table-cols");
    if (list) {
      const lr = list.getBoundingClientRect();
      const top = (lr.top - base.top) / z + 6;
      const bottom = (lr.bottom - base.top) / z - 6;
      if (bottom > top) p.y = Math.min(Math.max(p.y, top), bottom);
    }
    cols[key] = p;
  });
  return { cols, boxes };
}

export default function ModelView() {
  const app = useApp();
  const startRun = useAnalysisRun();
  const readOnly = !!app.session?.readOnly;
  const [tables, setTables] = useState<ModelTable[]>([]);
  const [rels, setRels] = useState<ModelRelationship[]>([]);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 48, y: 48 });
  const [viewportReady, setViewportReady] = useState(false);
  const [hover, setHover] = useState(false);
  const [draft, setDraft] = useState<Record<string, Pt>>({});
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [editor, setEditor] = useState<{ id: string; x: number; y: number } | null>(null);
  const [dialog, setDialog] = useState<ImportDraft | null>(null);
  const [rename, setRename] = useState<{ id: string; name: string; error: string | null } | null>(null);
  const [keyFor, setKeyFor] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<string | null>(null);
  const [colDrag, setColDrag] = useState<{ name: string; x: number; y: number } | null>(null);
  /** Bumps only after a resting DOM measure — never during drag. */
  const [geomVer, setGeomVer] = useState(0);
  const surfaceRef = useRef<HTMLDivElement>(null);
  const worldRef = useRef<HTMLDivElement>(null);
  const zoomRef = useRef(zoom);
  const panRef = useRef(pan);
  const blobRef = useRef<Record<string, unknown>>({});
  const viewGen = useRef(0);
  const dragCleanup = useRef<(() => void) | null>(null);
  const ingestRef = useRef<(paths: string[]) => Promise<void>>(async () => {});
  const baseGeomRef = useRef<Geom>({ cols: {}, boxes: {} });
  const draftRef = useRef(draft);
  zoomRef.current = zoom;
  panRef.current = pan;
  draftRef.current = draft;

  const applyBatch = useCallback((batch: RowBatchResult) => {
    app.noteSession(batch.session);
    setTables((list) => {
      const rest = list.filter((t) => t.id !== batch.table.id);
      return [...rest, batch.table].sort((a, b) => a.sort - b.sort || a.name.localeCompare(b.name, "th"));
    });
    app.toast(batchSummary(batch));
  }, [app]);

  const openDraft = useCallback((path: string, preview: TableFilePreview): ImportDraft => ({
    path,
    preview,
    name: preview.suggestedName,
    nameDirty: false,
    kind: "imported",
    key: "",
    columns: preview.columns.map((c) => ({ name: c.name, type: c.type })),
    askMatch: preview.matchedTableId != null,
    busy: false,
    error: null,
  }), []);

  const ingestPaths = useCallback(async (paths: string[]) => {
    if (app.session?.readOnly) {
      app.toast(th.modelReadOnly);
      return;
    }
    const ok = paths.filter((p) => /\.(csv|xlsx|xls|xlsm)$/i.test(p));
    let opened = false;
    let extra = 0;
    for (const path of ok) {
      try {
        const preview = await api.previewTableFile(path, null);
        if (preview.matchedTableId) {
          applyBatch(await api.appendRows(preview.matchedTableId, path, preview.sheet));
        } else if (!opened) {
          opened = true;
          setDialog(openDraft(path, preview));
        } else {
          extra += 1;
        }
      } catch (e) {
        app.toast(errMsg(e));
      }
    }
    if (extra > 0) app.toast(th.modelMoreFiles.replace("{n}", String(extra)));
  }, [app, applyBatch, openDraft]);
  ingestRef.current = ingestPaths;

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const [t, r] = await Promise.all([api.listTables(), api.listRelationships()]);
        if (!alive) return;
        setTables(t);
        setRels(r);
        setLoadErr(null);
      } catch (e) {
        if (alive) setLoadErr(errMsg(e));
      }
    })();
    return () => { alive = false; };
    // reload when file or table count changes — not on every dirty tick (avoids wipe during drag/import)
  }, [app.session?.path, app.session?.tableCount]);

  // a run (button, chat, or another view) changed row counts / "มีข้อมูลใหม่" badges
  useEffect(() => {
    const onDone = () => {
      void api.listTables().then(setTables).catch(() => undefined);
    };
    window.addEventListener(ANALYSIS_DONE_EVENT, onDone);
    return () => window.removeEventListener(ANALYSIS_DONE_EVENT, onDone);
  }, []);

  useEffect(() => {
    const gen = ++viewGen.current;
    setViewportReady(false);
    const path = app.session?.path;
    setZoom(1);
    setPan({ x: 48, y: 48 });
    if (!path) {
      blobRef.current = {};
      setViewportReady(true);
      return;
    }
    let alive = true;
    api.getUiState(path).then((raw) => {
      if (!alive || viewGen.current !== gen) return;
      const blob = raw && typeof raw === "object" && !Array.isArray(raw) ? { ...(raw as Record<string, unknown>) } : {};
      blobRef.current = blob;
      const model = blob.model;
      if (model && typeof model === "object" && !Array.isArray(model)) {
        const o = model as Record<string, unknown>;
        if (typeof o.zoom === "number") setZoom(clampZoom(o.zoom));
        if (typeof o.panX === "number" && typeof o.panY === "number") setPan({ x: o.panX, y: o.panY });
      }
      setViewportReady(true);
    }).catch(() => {
      if (alive && viewGen.current === gen) setViewportReady(true);
    });
    return () => { alive = false; };
  }, [app.session?.path]);

  useEffect(() => {
    if (!viewportReady || !app.session?.path) return;
    const path = app.session.path;
    const gen = viewGen.current;
    const handle = window.setTimeout(() => {
      if (viewGen.current !== gen) return;
      const next = { ...blobRef.current, model: { zoom, panX: pan.x, panY: pan.y } };
      blobRef.current = next;
      api.setUiState(path, next).catch(() => {});
    }, 400);
    return () => window.clearTimeout(handle);
  }, [zoom, pan, viewportReady, app.session?.path]);

  useEffect(() => {
    if (api.mock) return;
    let off: (() => void) | null = null;
    let alive = true;
    import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview().onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") setHover(true);
        else if (p.type === "leave") setHover(false);
        else if (p.type === "drop") {
          setHover(false);
          const paths = p.paths.filter((x) => /\.(csv|xlsx|xls|xlsm)$/i.test(x));
          if (paths.length) void ingestRef.current(paths);
        }
      }),
    ).then((f) => { if (alive) off = f; else f(); }).catch(() => {});
    return () => { alive = false; off?.(); };
  }, []);

  useEffect(() => () => dragCleanup.current?.(), []);

  useEffect(() => {
    const el = surfaceRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      const sx = e.clientX - rect.left;
      const sy = e.clientY - rect.top;
      const z = zoomRef.current || 1;
      const next = clampZoom(z * (e.deltaY < 0 ? 1.1 : 1 / 1.1));
      const p = panRef.current;
      const wx = (sx - p.x) / z;
      const wy = (sy - p.y) / z;
      setZoom(next);
      setPan({ x: sx - wx * next, y: sy - wy * next });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  const fit = useCallback(() => {
    const el = surfaceRef.current;
    if (!el || tables.length === 0) {
      setZoom(1);
      setPan({ x: 48, y: 48 });
      return;
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const t of tables) {
      const pos = draft[t.id] ?? { x: t.boxX, y: t.boxY };
      minX = Math.min(minX, pos.x);
      minY = Math.min(minY, pos.y);
      maxX = Math.max(maxX, pos.x + BOX_W);
      maxY = Math.max(maxY, pos.y + boxHeight(t));
    }
    const pad = 48;
    const z = clampZoom(Math.min((el.clientWidth - pad * 2) / Math.max(1, maxX - minX), (el.clientHeight - pad * 2) / Math.max(1, maxY - minY)));
    setZoom(z);
    setPan({ x: el.clientWidth / 2 - ((minX + maxX) / 2) * z, y: el.clientHeight / 2 - ((minY + maxY) / 2) * z });
  }, [tables, draft]);

  const zoomBy = useCallback((factor: number) => {
    const el = surfaceRef.current;
    const z = zoomRef.current || 1;
    const next = clampZoom(z * factor);
    if (!el) {
      setZoom(next);
      return;
    }
    const sx = el.clientWidth / 2;
    const sy = el.clientHeight / 2;
    const p = panRef.current;
    setZoom(next);
    setPan({ x: sx - ((sx - p.x) / z) * next, y: sy - ((sy - p.y) / z) * next });
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (e.key === "0") {
        e.preventDefault();
        fit();
      } else if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        zoomBy(1.1);
      } else if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        zoomBy(1 / 1.1);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [fit, zoomBy]);

  // Idle only: measure DOM into a ref. Drag path must not setState here (was max-update-depth / white screen).
  useLayoutEffect(() => {
    if (Object.keys(draft).length > 0) return;
    const world = worldRef.current;
    if (!world) return;
    const measured = measureWorldGeom(world, zoom);
    if (geomEqual(baseGeomRef.current, measured)) return;
    baseGeomRef.current = measured;
    setGeomVer((n) => n + 1);
  }, [tables, rels, zoom, draft]);

  useEffect(() => {
    const el = surfaceRef.current;
    if (!el) return;
    let raf = 0;
    const ro = new ResizeObserver(() => {
      if (Object.keys(draftRef.current).length > 0) return;
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        if (Object.keys(draftRef.current).length > 0) return;
        const world = worldRef.current;
        if (!world) return;
        const measured = measureWorldGeom(world, zoomRef.current || 1);
        if (geomEqual(baseGeomRef.current, measured)) return;
        baseGeomRef.current = measured;
        setGeomVer((n) => n + 1);
      });
    });
    ro.observe(el);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, []);

  // A box's column list scrolled: re-measure on the next frame (lines follow the visible rows).
  const remeasureRaf = useRef(0);
  const remeasure = useCallback(() => {
    cancelAnimationFrame(remeasureRaf.current);
    remeasureRaf.current = requestAnimationFrame(() => {
      if (Object.keys(draftRef.current).length > 0) return;
      const world = worldRef.current;
      if (!world) return;
      const measured = measureWorldGeom(world, zoomRef.current || 1);
      if (geomEqual(baseGeomRef.current, measured)) return;
      baseGeomRef.current = measured;
      setGeomVer((n) => n + 1);
    });
  }, []);

  // Live endpoints: resting measure + draft offset (render-time, no setState).
  const geom = offsetGeom(baseGeomRef.current, tables, draft);
  void geomVer;

  useEffect(() => {
    if (!menu && !editor) return;
    const down = (e: PointerEvent) => {
      const el = e.target as HTMLElement | null;
      if (el?.closest(".model-menu")) return;
      setMenu(null);
      setEditor(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setMenu(null);
        setEditor(null);
      }
    };
    window.addEventListener("pointerdown", down);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", down);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu, editor]);

  function trackDrag(move: (ev: PointerEvent) => void, up: (ev: PointerEvent) => void) {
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

  function startPan(e: ReactPointerEvent) {
    if (e.button !== 0) return;
    const t = e.target as HTMLElement;
    if (t.closest(".model-table-box, button, .rel-label, .model-menu, .canvas-lines")) return;
    const origin = panRef.current;
    const sx = e.clientX;
    const sy = e.clientY;
    trackDrag(
      (ev) => setPan({ x: origin.x + ev.clientX - sx, y: origin.y + ev.clientY - sy }),
      () => {},
    );
  }

  function startMove(e: ReactPointerEvent, table: ModelTable, x0: number, y0: number) {
    if (readOnly || e.button !== 0) return;
    const t = e.target as HTMLElement;
    if (t.closest("button")) return;
    e.stopPropagation();
    const sx = e.clientX;
    const sy = e.clientY;
    trackDrag(
      (ev) => {
        const z = zoomRef.current || 1;
        setDraft((d) => ({
          ...d,
          [table.id]: {
            x: clampBox(x0 + (ev.clientX - sx) / z),
            y: clampBox(y0 + (ev.clientY - sy) / z),
          },
        }));
      },
      (ev) => {
        const z = zoomRef.current || 1;
        const x = clampBox(x0 + (ev.clientX - sx) / z);
        const y = clampBox(y0 + (ev.clientY - sy) / z);
        if (Math.abs(x - x0) < 1 && Math.abs(y - y0) < 1) {
          setDraft((d) => {
            const next = { ...d };
            delete next[table.id];
            return next;
          });
          return;
        }
        // Keep the box where the user dropped it while the save round-trips (avoids snap-back / crooked lines).
        setTables((list) => list.map((item) => (item.id === table.id ? { ...item, boxX: x, boxY: y } : item)));
        setDraft((d) => {
          const next = { ...d };
          delete next[table.id];
          return next;
        });
        api.setTableBox(table.id, x, y, table.collapsed).then((saved) => {
          app.noteSession(saved.session);
          setTables((list) => list.map((item) => {
            if (item.id !== table.id) return item;
            const next = saved.table;
            return {
              ...item,
              ...next,
              columns: next.columns?.length ? next.columns : item.columns,
            };
          }));
        }).catch((err) => app.toast(errMsg(err)));
      },
    );
  }

  function startLink(e: ReactPointerEvent, tableId: string, col: string) {
    if (readOnly || e.button !== 0) return;
    e.stopPropagation();
    const sx = e.clientX;
    const sy = e.clientY;
    let moved = false;
    trackDrag(
      (ev) => {
        if (Math.hypot(ev.clientX - sx, ev.clientY - sy) > 4) {
          moved = true;
          setColDrag({ name: col, x: ev.clientX, y: ev.clientY });
        }
      },
      (ev) => {
        setColDrag(null);
        if (!moved) return;
        const raw = document.elementFromPoint(ev.clientX, ev.clientY)?.closest("[data-anchor]")?.getAttribute("data-anchor");
        const hit = raw ? parseAnchor(raw) : null;
        if (!hit || hit[0] === tableId) return;
        api.createRelationship(tableId, col, hit[0], hit[1]).then((saved) => {
          const rel = saved.relationship;
          app.noteSession(saved.session);
          setRels((list) => [...list.filter((r) => r.id !== rel.id), rel]);
          docUndo.push({
            label: th.modelRelEdit,
            undo: async () => {
              const session = await api.deleteRelationship(rel.id);
              app.noteSession(session);
              setRels((list) => list.filter((r) => r.id !== rel.id));
            },
            redo: async () => {
              const again = await api.createRelationship(rel.fromTable, rel.fromCol, rel.toTable, rel.toCol);
              app.noteSession(again.session);
              setRels((list) => [...list.filter((r) => r.id !== again.relationship.id), again.relationship]);
            },
          });
        }).catch((err) => app.toast(errMsg(err)));
      },
    );
  }

  async function toggleCollapse(table: ModelTable) {
    if (readOnly) return;
    try {
      const saved = await api.setTableBox(table.id, table.boxX, table.boxY, !table.collapsed);
      app.noteSession(saved.session);
      setTables((list) => list.map((item) => (item.id === table.id ? saved.table : item)));
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  async function collapseAll() {
    if (readOnly) return;
    for (const table of tables) {
      if (table.collapsed) continue;
      try {
        const saved = await api.setTableBox(table.id, table.boxX, table.boxY, true);
        app.noteSession(saved.session);
        setTables((list) => list.map((item) => (item.id === table.id ? saved.table : item)));
      } catch (e) {
        app.toast(errMsg(e));
        return;
      }
    }
  }

  async function pickAndPreview() {
    if (readOnly) return;
    const path = await api.pickFile(FILE_FILTER);
    if (!path) return;
    try {
      setDialog(openDraft(path, await api.previewTableFile(path, null)));
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  async function appendPicked(table: ModelTable) {
    if (readOnly) return;
    const path = await api.pickFile(FILE_FILTER);
    if (!path) return;
    try {
      const preview = await api.previewTableFile(path, null);
      if (preview.headerSignature !== table.headerSignature) {
        setDialog(openDraft(path, preview));
        return;
      }
      applyBatch(await api.appendRows(table.id, path, preview.sheet));
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  async function commitImport() {
    if (!dialog || readOnly) return;
    setDialog({ ...dialog, busy: true, error: null });
    try {
      const batch = await api.importTable({
        path: dialog.path,
        sheet: dialog.preview.sheet,
        name: dialog.name,
        kind: dialog.kind,
        keyColumn: dialog.key || null,
        columns: dialog.columns.map((c) => ({ name: c.name, type: c.type })),
      });
      applyBatch(batch);
      setDialog(null);
    } catch (e) {
      setDialog((d) => d && { ...d, busy: false, error: errMsg(e) });
    }
  }

  async function commitAppend() {
    if (!dialog?.preview.matchedTableId || readOnly) return;
    setDialog({ ...dialog, busy: true, error: null });
    try {
      applyBatch(await api.appendRows(dialog.preview.matchedTableId, dialog.path, dialog.preview.sheet));
      setDialog(null);
    } catch (e) {
      setDialog((d) => d && { ...d, busy: false, error: errMsg(e) });
    }
  }

  async function changeSheet(sheet: string) {
    if (!dialog) return;
    setDialog({ ...dialog, busy: true, error: null });
    try {
      const preview = await api.previewTableFile(dialog.path, sheet);
      setDialog((d) => d && {
        ...d,
        busy: false,
        preview,
        columns: preview.columns.map((c) => ({ name: c.name, type: c.type })),
        key: d.key && preview.columns.some((c) => c.name === d.key) ? d.key : "",
        askMatch: preview.matchedTableId != null,
        name: d.nameDirty ? d.name : preview.suggestedName,
      });
    } catch (e) {
      setDialog((d) => d && { ...d, busy: false, error: errMsg(e) });
    }
  }

  async function commitRename() {
    if (!rename) return;
    try {
      const saved = await api.renameTable(rename.id, rename.name);
      app.noteSession(saved.session);
      setTables((list) => list.map((item) => (item.id === saved.table.id ? saved.table : item)));
      setRename(null);
    } catch (e) {
      setRename((r) => r && { ...r, error: errMsg(e) });
    }
  }

  async function commitKey(column: string) {
    if (!keyFor) return;
    try {
      const saved = await api.setKeyColumn(keyFor, column || null);
      app.noteSession(saved.session);
      setTables((list) => list.map((item) => (item.id === saved.table.id ? saved.table : item)));
      setKeyFor(null);
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  async function removeTable(id: string) {
    const session = await api.deleteTable(id);
    app.noteSession(session);
    setTables((list) => list.filter((t) => t.id !== id));
    setRels((list) => list.filter((r) => r.fromTable !== id && r.toTable !== id));
  }

  async function patchRel(id: string, cardinality: string | null, active: boolean | null) {
    try {
      const saved = await api.updateRelationship(id, cardinality, active);
      app.noteSession(saved.session);
      setRels((list) => list.map((r) => (r.id === id ? saved.relationship : r)));
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  async function removeRel(id: string) {
    try {
      const session = await api.deleteRelationship(id);
      app.noteSession(session);
      setRels((list) => list.filter((r) => r.id !== id));
      setEditor(null);
    } catch (e) {
      app.toast(errMsg(e));
    }
  }

  const menuTable = menu ? tables.find((t) => t.id === menu.id) : undefined;
  const editRel = editor ? rels.find((r) => r.id === editor.id) : undefined;
  const keyTable = keyFor ? tables.find((t) => t.id === keyFor) : undefined;
  const matchedName = dialog?.preview.matchedTableId
    ? tables.find((t) => t.id === dialog.preview.matchedTableId)?.name
    : undefined;

  function endPoint(tableId: string, col: string) {
    return geom.cols[anchorKey(tableId, col)] ?? geom.boxes[tableId];
  }
  function relEnds(rel: ModelRelationship): { a: Pt; b: Pt } | null {
    const from = endPoint(rel.fromTable, rel.fromCol);
    const to = endPoint(rel.toTable, rel.toCol);
    if (!from || !to) return null;
    return { a: edgePoint(from, to), b: edgePoint(to, from) };
  }

  // AI settings window: undefined = closed, null = new analysis, id = edit that analysis
  const [anSettings, setAnSettings] = useState<string | null | undefined>(undefined);
  const askAnalysis = (send = false) => {
    void send;
    // the existing analysis when there is one, otherwise a new one
    const existing = tables.find((t) => t.kind === "analysis");
    setAnSettings(existing ? existing.id : null);
  };

  const runPendingAnalysis = async (table: ModelTable) => {
    if (readOnly) return;
    await startRun(table.id, true);
  };

  return (
    <div className="doc-view model-view">
      <div className="doc-view-toolbar">
        <div className="doc-toolbar-group">
          <button type="button" className="btn btn-primary" disabled={readOnly} title={readOnly ? th.modelReadOnly : undefined} onClick={() => void pickAndPreview()}>
            <Import size={16} strokeWidth={1.8} />
            {th.modelImport}
          </button>
          <button
            type="button"
            className="btn"
            disabled={readOnly}
            title={th.modelRunAnalysisHint}
            onClick={() => askAnalysis(true)}
          >
            <Sparkles size={16} strokeWidth={1.8} aria-hidden />
            {th.modelRunAnalysis}
          </button>
          <span className="doc-toolbar-meta muted">{tables.length.toLocaleString("th-TH")} {th.modelTableCount}</span>
          {loadErr && <span className="form-error" role="alert">{loadErr}</span>}
        </div>
        <div className="doc-toolbar-group">
          <button type="button" className="icon-btn bordered" aria-label={th.zoomOut} onClick={() => zoomBy(1 / 1.1)}>
            <Minus size={16} strokeWidth={1.8} />
          </button>
          <span className="doc-zoom-label">{Math.round(zoom * 100)}%</span>
          <button type="button" className="icon-btn bordered" aria-label={th.zoomIn} onClick={() => zoomBy(1.1)}>
            <Plus size={16} strokeWidth={1.8} />
          </button>
          <button type="button" className="btn" onClick={fit}>
            <Maximize2 size={16} strokeWidth={1.8} />
            {th.modelFit}
          </button>
          <button type="button" className="btn" disabled={readOnly || tables.length === 0} onClick={() => void collapseAll()}>
            <ChevronsDown size={16} strokeWidth={1.8} />
            {th.modelCollapseAll}
          </button>
        </div>
      </div>
      <div
        ref={surfaceRef}
        className={`canvas-surface model-canvas${hover ? " drop-hover" : ""}`}
        style={{ backgroundPosition: `${pan.x}px ${pan.y}px` }}
        onPointerDown={startPan}
        onContextMenu={(e) => {
          e.preventDefault();
          const id = (e.target as HTMLElement).closest("[data-table]")?.getAttribute("data-table");
          if (id) setMenu({ id, x: e.clientX, y: e.clientY });
        }}
        onDragOver={(e) => {
          if (!api.mock) return;
          e.preventDefault();
          setHover(true);
        }}
        onDragLeave={() => { if (api.mock) setHover(false); }}
        onDrop={(e) => {
          if (!api.mock) return;
          e.preventDefault();
          setHover(false);
          const paths = [...e.dataTransfer.files].map((f) => `C:\\Users\\me\\Downloads\\${f.name}`);
          if (paths.length) void ingestPaths(paths);
        }}
      >
        <div ref={worldRef} className="canvas-world" style={{ transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})` }}>
          <svg className="canvas-lines" width={WORLD} height={WORLD} viewBox={`0 0 ${WORLD} ${WORLD}`}>
            {rels.map((rel) => {
              const ends = relEnds(rel);
              if (!ends) return null;
              const d = curve(ends.a, ends.b);
              return (
                <g key={rel.id}>
                  <path
                    d={d}
                    className="rel-hit"
                    onClick={(e) => setEditor({ id: rel.id, x: e.clientX, y: e.clientY })}
                  />
                  <path d={d} className={`rel-stroke${rel.active ? "" : " inactive"}`} />
                </g>
              );
            })}
          </svg>
          {tables.map((table) => {
            const pos = draft[table.id] ?? { x: table.boxX, y: table.boxY };
            return (
              <article
                key={table.id}
                className={`model-table-box ${table.kind}${table.collapsed ? " collapsed" : ""}`}
                data-table={table.id}
                style={{ left: pos.x, top: pos.y }}
              >
                <div
                  className="model-table-head"
                  data-box={table.id}
                  onPointerDown={(e) => startMove(e, table, pos.x, pos.y)}
                >
                  <span className={`kind-badge ${table.kind}`}>{kindLabel(table.kind)}</span>
                  <span className="model-table-name" title={table.name}>{table.name}</span>
                  <span className="model-table-rows">{table.rowCount.toLocaleString("th-TH")}</span>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={table.collapsed ? th.expandTable : th.collapseTable}
                    disabled={readOnly}
                    onPointerDown={(e) => e.stopPropagation()}
                    onClick={() => void toggleCollapse(table)}
                  >
                    {table.collapsed ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronUp size={16} strokeWidth={1.8} />}
                  </button>
                </div>
                {!table.collapsed && (
                  <>
                    <ul className="model-table-cols" onScroll={remeasure}>
                      {(table.columns ?? []).map((col) => (
                        <li
                          key={col.name}
                          className={col.name === table.keyColumn ? "key-col" : undefined}
                          data-anchor={anchorKey(table.id, col.name)}
                          onPointerDown={(e) => startLink(e, table.id, col.name)}
                        >
                          <span>{col.name}</span>
                          {col.name === table.keyColumn && <span className="key-badge">{th.keyColumn}</span>}
                        </li>
                      ))}
                    </ul>
                    {table.pendingRows > 0 && (
                      <button
                        type="button"
                        className="model-pending"
                        disabled={readOnly}
                        onClick={() => void runPendingAnalysis(table)}
                      >
                        {th.modelPending} {table.pendingRows.toLocaleString("th-TH")} แถว · {th.modelUpdateHint}
                      </button>
                    )}
                  </>
                )}
              </article>
            );
          })}
        </div>
        <div className="rel-layer">
          {rels.map((rel) => {
            const ends = relEnds(rel);
            if (!ends) return null;
            const { a, b } = ends;
            return (
              <button
                key={rel.id}
                type="button"
                className={`rel-label${rel.active ? "" : " inactive"}`}
                style={{ left: pan.x + ((a.x + b.x) / 2) * zoom, top: pan.y + ((a.y + b.y) / 2) * zoom }}
                onClick={(e) => setEditor({ id: rel.id, x: e.clientX, y: e.clientY })}
              >
                {relText(rel)}
              </button>
            );
          })}
        </div>
        {tables.length === 0 && !loadErr && <div className="model-empty">{th.modelEmpty}</div>}
        {hover && <div className="model-drop-hint">{th.modelDropHint}</div>}
      </div>

      {anSettings !== undefined && (
        <AnalysisSettingsDialog
          tableId={anSettings}
          onClose={() => setAnSettings(undefined)}
          onSaved={(id, run, isNew) => {
            void api.listTables().then(setTables).catch(() => undefined);
            void api.fileSession().then((s) => { if (s) app.noteSession(s); }).catch(() => undefined);
            if (run) void startRun(id, isNew);
          }}
        />
      )}
      {menu && menuTable && createPortal(
        <div className="popover model-menu" style={{ left: menu.x, top: menu.y }} role="menu">
          <button type="button" className="menu-item" disabled={readOnly || menuTable.kind === "analysis"} onClick={() => { setMenu(null); void appendPicked(menuTable); }}>
            {th.modelMenuAppend}
          </button>
          <button type="button" className="menu-item" disabled={readOnly} onClick={() => { setMenu(null); setKeyFor(menuTable.id); }}>
            {th.modelMenuKey}
          </button>
          <button type="button" className="menu-item" disabled={readOnly} onClick={() => { setMenu(null); setRename({ id: menuTable.id, name: menuTable.name, error: null }); }}>
            {th.modelMenuRename}
          </button>
          <button type="button" className="menu-item" disabled={readOnly} onClick={() => { setMenu(null); void toggleCollapse(menuTable); }}>
            {menuTable.collapsed ? th.modelMenuExpand : th.modelMenuCollapse}
          </button>
          {menuTable.kind === "analysis" && (
            <button type="button" className="menu-item" disabled={readOnly} onClick={() => { setMenu(null); setAnSettings(menuTable.id); }}>
              {th.anSettings}
            </button>
          )}
          {menuTable.kind !== "analysis" && (
            <button type="button" className="menu-item" disabled={readOnly} onClick={() => { setMenu(null); setAnSettings(null); }}>
              {th.anTitleNew}
            </button>
          )}
          <div className="menu-sep" />
          <button type="button" className="menu-item danger" disabled={readOnly} onClick={() => { setMenu(null); setPendingDelete(menuTable.id); }}>
            {th.modelMenuDelete}
          </button>
        </div>,
        document.body,
      )}

      {editor && editRel && createPortal(
        <div className="popover model-menu" style={{ left: editor.x, top: editor.y }} role="dialog" aria-label={th.modelRelEdit}>
          <p className="model-rel-rate">{relText(editRel)}</p>
          <label className="field">
            <span className="field-label">{th.modelCardinality}</span>
            <select
              className="select"
              value={editRel.cardinality}
              disabled={readOnly}
              onChange={(e) => void patchRel(editRel.id, e.target.value, null)}
            >
              <option value="one_to_one">{th.modelCardOneOne}</option>
              <option value="one_to_many">{th.modelCardOneMany}</option>
              <option value="many_to_one">{th.modelCardManyOne}</option>
            </select>
          </label>
          <label className="check-row">
            <input
              type="checkbox"
              checked={editRel.active}
              disabled={readOnly}
              onChange={(e) => void patchRel(editRel.id, null, e.target.checked)}
            />
            {th.modelRelActive}
          </label>
          <button type="button" className="menu-item danger" disabled={readOnly} onClick={() => void removeRel(editRel.id)}>
            {th.modelRelDelete}
          </button>
        </div>,
        document.body,
      )}

      {colDrag && createPortal(
        <div className="model-ghost" style={{ left: colDrag.x + 12, top: colDrag.y + 12 }}>{colDrag.name}</div>,
        document.body,
      )}

      {dialog && (
        <Modal title={th.modelImportTitle} subtitle={dialog.preview.fileName} onClose={() => { if (!dialog.busy) setDialog(null); }} width={560}>
          {dialog.preview.sheets.length > 1 && (
            <label className="field">
              <span className="field-label">{th.modelSheet}</span>
              <select className="select" value={dialog.preview.sheet} disabled={dialog.busy} onChange={(e) => void changeSheet(e.target.value)}>
                {dialog.preview.sheets.map((s) => <option key={s} value={s}>{s}</option>)}
              </select>
            </label>
          )}
          {dialog.askMatch ? (
            <p>{th.modelMatchAsk}{matchedName ? ` «${matchedName}»` : ""}</p>
          ) : (
            <>
              <label className="field">
                <span className="field-label">{th.modelTableName}</span>
                <input className="input" value={dialog.name} disabled={dialog.busy} onChange={(e) => setDialog({ ...dialog, name: e.target.value, nameDirty: true })} />
              </label>
              <div className="model-kind-pick" role="radiogroup" aria-label={th.modelKindPick}>
                <label className="check-row">
                  <input type="radio" name="table-kind" checked={dialog.kind === "imported"} disabled={dialog.busy} onChange={() => setDialog({ ...dialog, kind: "imported" })} />
                  {th.modelKindData}
                </label>
                <label className="check-row">
                  <input type="radio" name="table-kind" checked={dialog.kind === "reference"} disabled={dialog.busy} onChange={() => setDialog({ ...dialog, kind: "reference" })} />
                  {th.modelKindReference}
                </label>
              </div>
              <label className="field">
                <span className="field-label">{th.modelMenuKey}</span>
                <select className="select" value={dialog.key} disabled={dialog.busy} onChange={(e) => setDialog({ ...dialog, key: e.target.value })}>
                  <option value="">{th.modelKeyNone}</option>
                  {dialog.columns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
                </select>
                {!dialog.key && <span className="field-hint">{th.modelNoKey}</span>}
              </label>
              <ul className="model-col-types">
                {dialog.columns.map((c) => (
                  <li key={c.name}>
                    <span>{c.name}</span>
                    <label>
                      <span className="sr-only">{th.modelColumnType}</span>
                      <select
                        className="select sm"
                        aria-label={`${c.name} ${th.modelColumnType}`}
                        value={c.type}
                        disabled={dialog.busy}
                        onChange={(e) => setDialog({
                          ...dialog,
                          columns: dialog.columns.map((col) => col.name === c.name ? { ...col, type: e.target.value } : col),
                        })}
                      >
                        <option value="text">{th.modelTypeText}</option>
                        <option value="number">{th.modelTypeNumber}</option>
                        <option value="date">{th.modelTypeDate}</option>
                        <option value="datetime">{th.modelTypeDatetime}</option>
                      </select>
                    </label>
                  </li>
                ))}
              </ul>
            </>
          )}
          {dialog.error && <p className="form-error" role="alert">{dialog.error}</p>}
          <div className="modal-actions">
            <button type="button" className="btn btn-lg" disabled={dialog.busy} onClick={() => setDialog(null)}>{th.cancel}</button>
            {dialog.askMatch ? (
              <>
                <button type="button" className="btn btn-lg" disabled={dialog.busy} onClick={() => setDialog({ ...dialog, askMatch: false })}>{th.modelCreateNew}</button>
                <button type="button" className="btn btn-lg btn-primary" disabled={dialog.busy} onClick={() => void commitAppend()}>{th.modelAppendInstead}</button>
              </>
            ) : (
              <button type="button" className="btn btn-lg btn-primary" disabled={dialog.busy} onClick={() => void commitImport()}>{th.modelImportTitle}</button>
            )}
          </div>
        </Modal>
      )}

      {rename && (
        <Modal title={th.modelMenuRename} onClose={() => setRename(null)}>
          <label className="field">
            <span className="field-label">{th.modelTableName}</span>
            <input className="input" value={rename.name} onChange={(e) => setRename({ ...rename, name: e.target.value, error: null })} />
          </label>
          {rename.error && <p className="form-error" role="alert">{rename.error}</p>}
          <div className="modal-actions">
            <button type="button" className="btn btn-lg" onClick={() => setRename(null)}>{th.cancel}</button>
            <button type="button" className="btn btn-lg btn-primary" onClick={() => void commitRename()}>{th.save}</button>
          </div>
        </Modal>
      )}

      {keyTable && (
        <Modal title={th.modelMenuKey} subtitle={keyTable.name} onClose={() => setKeyFor(null)}>
          <label className="field">
            <span className="field-label">{th.keyColumn}</span>
            <select className="select" defaultValue={keyTable.keyColumn ?? ""} onChange={(e) => void commitKey(e.target.value)}>
              <option value="">{th.modelKeyNone}</option>
              {keyTable.columns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
            </select>
          </label>
          <div className="modal-actions">
            <button type="button" className="btn btn-lg" onClick={() => setKeyFor(null)}>{th.close}</button>
          </div>
        </Modal>
      )}

      {pendingDelete && (
        <ConfirmDialog
          title={th.modelMenuDelete}
          body={`${th.modelDeleteBody} «${tables.find((t) => t.id === pendingDelete)?.name ?? ""}»`}
          confirmLabel={th.delete}
          danger
          onCancel={() => setPendingDelete(null)}
          onConfirm={async () => {
            try {
              await removeTable(pendingDelete);
            } catch (e) {
              app.toast(errMsg(e));
            }
            setPendingDelete(null);
          }}
        />
      )}

      <AgentChat scope="model" />
    </div>
  );
}
