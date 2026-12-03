import { useEffect, useMemo, useRef, useState } from "react";
import {
  BarChart3,
  ChevronDown,
  ChevronRight,
  LayoutGrid,
  LineChart,
  MoreHorizontal,
  PieChart,
  Search,
  SlidersHorizontal,
  Square,
  Table2,
  X,
} from "lucide-react";
import { th } from "../i18n/th";
import { ANALYSIS_DONE_EVENT } from "./AnalysisRun";
import { api } from "../lib/api";
import { fieldChipLabel, splitDatePart } from "../lib/reportPivot";
import { beginFieldDrag, FIELD_DROP_EVENT, type FieldDropDetail } from "../lib/fieldDrag";
import type {
  DocColumnKind,
  DocTableSummary,
  ReportDrillInfo,
  ReportFieldZone,
  ReportVisual,
  ReportVisualPatch,
  ReportVisualType,
} from "../lib/types";

const ALL_TYPES: ReportVisualType[] = ["pivot", "table", "bar", "stacked_bar", "line", "donut", "card", "slicer"];

const TYPE_ICONS: Record<ReportVisualType, typeof Table2> = {
  pivot: LayoutGrid,
  table: Table2,
  bar: BarChart3,
  stacked_bar: BarChart3,
  line: LineChart,
  donut: PieChart,
  card: Square,
  slicer: SlidersHorizontal,
};


type ZoneDef = { id: ReportFieldZone; label: string; multi: boolean };

function zonesFor(type: ReportVisualType): ZoneDef[] {
  if (type === "pivot") {
    return [
      { id: "filters", label: th.reportZoneFilters, multi: true },
      { id: "rows", label: th.reportZoneRows, multi: true },
      { id: "cols", label: th.reportZoneCols, multi: true },
      { id: "values", label: th.reportZoneValues, multi: true },
    ];
  }
  if (type === "bar" || type === "stacked_bar" || type === "line") {
    return [
      { id: "x", label: th.reportZoneX, multi: false },
      { id: "y", label: th.reportZoneY, multi: false },
      { id: "legend", label: th.reportZoneLegend, multi: false },
      { id: "filters", label: th.reportZoneFilters, multi: true },
      { id: "tooltip", label: th.reportZoneTooltip, multi: true },
    ];
  }
  if (type === "donut") {
    return [
      { id: "legend", label: th.reportZoneLegend, multi: false },
      { id: "values", label: th.reportZoneValues, multi: false },
      { id: "filters", label: th.reportZoneFilters, multi: true },
    ];
  }
  if (type === "card") {
    return [
      { id: "measure", label: th.reportZoneMeasure, multi: false },
      { id: "compare", label: th.reportZoneCompare, multi: false },
      { id: "filters", label: th.reportZoneFilters, multi: true },
    ];
  }
  if (type === "slicer") {
    return [{ id: "field", label: th.reportZoneField, multi: false }];
  }
  return [{ id: "columns", label: th.reportZoneColumns, multi: true }];
}

function readList(fields: Record<string, unknown>, zone: ReportFieldZone): string[] {
  const raw = fields[zone];
  if (Array.isArray(raw)) return raw.map(String).filter(Boolean);
  if (typeof raw === "string" && raw.trim()) return [raw.trim()];
  return [];
}

function writeList(fields: Record<string, unknown>, zone: ReportFieldZone, list: string[], multi: boolean): Record<string, unknown> {
  const next = { ...fields };
  if (list.length === 0) delete next[zone];
  else if (multi) next[zone] = list;
  else next[zone] = list[0];
  return next;
}

type Meta = Record<string, Record<string, unknown>>;

function metaOf(fields: Record<string, unknown>): Meta {
  return { ...((fields.meta as Meta | undefined) ?? {}) };
}

/** Power BI-style: where a ticked column goes, by visual type, column kind and what is filled. */
function autoZone(type: ReportVisualType, kind: DocColumnKind, fields: Record<string, unknown>): { zone: ZoneDef; agg?: string } {
  const zs = zonesFor(type);
  const z = (id: ReportFieldZone) => zs.find((x) => x.id === id) ?? zs[0];
  const empty = (id: ReportFieldZone) => readList(fields, id).length === 0;
  const num = kind === "number";
  switch (type) {
    case "pivot":
      if (num) return { zone: z("values"), agg: "sum" };
      if (kind === "date" && !empty("rows") && empty("cols")) return { zone: z("cols") };
      return { zone: z("rows") };
    case "bar":
    case "stacked_bar":
    case "line":
      if (empty("x") && !num) return { zone: z("x") };
      if (num && empty("y")) return { zone: z("y"), agg: "sum" };
      if (empty("legend") && !num) return { zone: z("legend") };
      return { zone: z("tooltip") };
    case "donut":
      if (num) return { zone: z("values"), agg: "sum" };
      if (empty("legend")) return { zone: z("legend") };
      return { zone: z("filters") };
    case "card":
      return { zone: z("measure"), agg: num ? "sum" : "count" };
    case "slicer":
      return { zone: z("field") };
    default:
      return { zone: zs[0] };
  }
}

const ALL_ZONES: ReportFieldZone[] = ["rows", "cols", "values", "filters", "x", "y", "legend", "tooltip", "measure", "compare", "field", "columns"];

/**
 * The table whose rows a visual counts = the biggest table among its fields (an Analysis table wins
 * a tie: its rows are the classified tickets). Chips of the old base keep it in their meta.
 */
function rebase(fields: Record<string, unknown>, tables: DocTableSummary[]): Record<string, unknown> {
  const meta = metaOf(fields);
  const oldBase = typeof fields.table === "string" ? fields.table : "";
  const used = new Set<string>();
  for (const zone of ALL_ZONES) {
    for (const c of readList(fields, zone)) {
      const key = `${zone}:${c}`;
      const tid = (meta[key]?.tableId as string | undefined) || oldBase;
      if (tid) used.add(tid);
      if (!meta[key]?.tableId && oldBase) meta[key] = { ...(meta[key] ?? {}), tableId: oldBase };
    }
  }
  const rank = (t: DocTableSummary) => t.rowCount * 2 + (t.kind === "analysis" ? 1 : 0);
  const best = tables.filter((t) => used.has(t.id)).sort((a, b) => rank(b) - rank(a))[0];
  const next: Record<string, unknown> = { ...fields, meta };
  if (best) next.table = best.id;
  if (Object.keys(meta).length === 0) delete next.meta;
  return next;
}

export function ReportInspector({
  visual,
  tab,
  onTab,
  drill,
  onClearDrill,
  onPatch,
  onCreateType,
  onOpenData,
  pane = "build",
}: {
  visual: ReportVisual | null;
  tab: "visual" | "data" | "detail";
  onTab: (t: "visual" | "data" | "detail") => void;
  drill: ReportDrillInfo | null;
  onClearDrill: () => void;
  onPatch: (patch: ReportVisualPatch) => Promise<void>;
  onCreateType: (type: ReportVisualType, fieldsJson?: Record<string, unknown>) => void;
  onOpenData: () => void;
  /** Power BI layout: "build" = visual types + field wells (+ details), "data" = table/column tree */
  pane?: "build" | "data";
}) {
  const [sub, setSub] = useState<"fields" | "format">("fields");
  const [tables, setTables] = useState<DocTableSummary[]>([]);
  const [search, setSearch] = useState("");
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [titleDraft, setTitleDraft] = useState(visual?.title ?? "");
  const [menu, setMenu] = useState<{ zone: ReportFieldZone; field: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [fmtOpen, setFmtOpen] = useState({ general: true, type: true });

  useEffect(() => {
    setTitleDraft(visual?.title ?? "");
  }, [visual?.id, visual?.title]);

  useEffect(() => {
    const load = () => void api.listDocTables().then(setTables).catch(() => setTables([]));
    load();
    // an Analysis run (from any view) adds / changes tables and row counts
    window.addEventListener(ANALYSIS_DONE_EVENT, load);
    return () => window.removeEventListener(ANALYSIS_DONE_EVENT, load);
  }, []);

  const zones = useMemo(() => (visual ? zonesFor(visual.type) : []), [visual]);
  const fields = visual?.fieldsJson ?? {};
  const format = visual?.formatJson ?? {};

  const filteredTables = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return tables;
    return tables
      .map((t) => ({
        ...t,
        columns: t.columns.filter((c) => c.name.toLowerCase().includes(q) || t.name.toLowerCase().includes(q)),
      }))
      .filter((t) => t.name.toLowerCase().includes(q) || t.columns.length > 0);
  }, [tables, search]);

  async function patch(p: ReportVisualPatch) {
    if (!visual || busy) return;
    setBusy(true);
    try {
      await onPatch(p);
    } finally {
      setBusy(false);
    }
  }

  function addField(zone: ReportFieldZone, column: string, multi: boolean, tableId?: string, extra?: Record<string, unknown>) {
    if (!visual) return;
    const cur = readList(fields, zone);
    const curTable = (metaOf(fields)[`${zone}:${column}`]?.tableId as string | undefined) ?? fields.table;
    if (cur.includes(column) && (!tableId || curTable === tableId)) return;
    // same name from another table replaces it (a zone holds one chip per name)
    const list = cur.includes(column) ? cur : multi ? [...cur, column] : [column];
    let nextFields = writeList(fields, zone, list, multi);
    if (!nextFields.table) nextFields.table = tableId ?? tables[0]?.id;
    if (tableId || extra) {
      const meta = metaOf(nextFields);
      meta[`${zone}:${column}`] = { ...(meta[`${zone}:${column}`] ?? {}), ...(tableId ? { tableId } : {}), ...(extra ?? {}) };
      nextFields.meta = meta;
    }
    nextFields = rebase(nextFields, tables);
    void patch({ fieldsJson: nextFields });
  }

  const chipTable = (zone: ReportFieldZone, column: string) =>
    (metaOf(fields)[`${zone}:${column}`]?.tableId as string | undefined) ?? (fields.table as string | undefined);

  /** zones of the selected visual that hold this table's column */
  const zonesWith = (tableId: string, column: string) =>
    zones.filter((z) => readList(fields, z.id).some((c) => splitDatePart(c).column === column && chipTable(z.id, c) === tableId));

  /** Data list checkbox (Power BI): tick = put it where it fits, untick = take it out of the visual. */
  function toggleData(t: DocTableSummary, column: string, kind: DocColumnKind) {
    if (!visual) {
      // nothing selected: start a pivot with this column (a number column becomes a value)
      const zone = kind === "number" ? "values" : "rows";
      onCreateType("pivot", {
        table: t.id,
        [zone]: [column],
        meta: { [`${zone}:${column}`]: { tableId: t.id, ...(kind === "number" ? { agg: "sum" } : {}) } },
      });
      return;
    }
    const inZones = zonesWith(t.id, column);
    if (inZones.length) {
      let next: Record<string, unknown> = { ...fields };
      const meta = metaOf(next);
      for (const z of inZones) {
        const all = readList(next, z.id);
        const gone = all.filter((c) => splitDatePart(c).column === column);
        next = writeList(next, z.id, all.filter((c) => !gone.includes(c)), z.multi);
        for (const c of gone) delete meta[`${z.id}:${c}`];
      }
      next.meta = meta;
      void patch({ fieldsJson: rebase(next, tables) });
      return;
    }
    const { zone, agg } = autoZone(visual.type, kind, fields);
    addField(zone.id, column, zone.multi, t.id, agg ? { agg } : undefined);
  }

  function removeField(zone: ReportFieldZone, column: string, multi: boolean) {
    if (!visual) return;
    const list = readList(fields, zone).filter((c) => c !== column);
    const next = writeList(fields, zone, list, multi);
    const meta = { ...((next.meta as Record<string, unknown>) ?? {}) };
    delete meta[`${zone}:${column}`];
    if (Object.keys(meta).length) next.meta = meta;
    else delete next.meta;
    void patch({ fieldsJson: next });
    setMenu(null);
  }

  /** Date chip in แถว/คอลัมน์ → three chips ปี › เดือน › วัน of the same column (Power BI hierarchy). */
  function splitDateHierarchy(zone: ReportFieldZone, name: string) {
    if (!visual) return;
    const { column } = splitDatePart(name);
    const meta = metaOf(fields);
    const tableId = (meta[`${zone}:${name}`]?.tableId as string | undefined) ?? undefined;
    const parts = ["year", "month", "day"].map((p) => `${column}@${p}`);
    const cur = readList(fields, zone);
    const at = cur.indexOf(name);
    const rest = cur.filter((c) => c !== name && !parts.includes(c));
    const list = [...rest.slice(0, Math.max(0, at)), ...parts, ...rest.slice(Math.max(0, at))];
    delete meta[`${zone}:${name}`];
    for (const p of parts) meta[`${zone}:${p}`] = tableId ? { tableId } : {};
    const next = writeList(fields, zone, list, true);
    next.meta = meta;
    void patch({ fieldsJson: rebase(next, tables) });
    setMenu(null);
  }

  function setChipMeta(zone: ReportFieldZone, column: string, patchMeta: Record<string, unknown>) {
    if (!visual) return;
    const meta = { ...((fields.meta as Record<string, unknown>) ?? {}) };
    const key = `${zone}:${column}`;
    meta[key] = { ...((meta[key] as object) ?? {}), ...patchMeta };
    void patch({ fieldsJson: { ...fields, meta } });
    setMenu(null);
  }

  // a column dropped from the Data pane (another instance of this component) onto one of our zones
  const dropRef = useRef<(d: FieldDropDetail) => void>(() => undefined);
  dropRef.current = (d) => {
    const zone = zones.find((z) => z.id === d.zone);
    if (!visual || !zone) return;
    addField(zone.id, d.column, zone.multi, d.tableId);
  };
  useEffect(() => {
    if (pane === "data") return;
    const on = (e: Event) => dropRef.current((e as CustomEvent<FieldDropDetail>).detail);
    window.addEventListener(FIELD_DROP_EVENT, on);
    return () => window.removeEventListener(FIELD_DROP_EVENT, on);
  }, [pane]);

  function setFormat(key: string, value: unknown) {
    if (!visual) return;
    const next = { ...format, [key]: value };
    if (value === false || value === "" || value == null) delete next[key];
    void patch({ formatJson: next });
  }

  const dataSearch = (
    <div className="data-field-search">
      <Search size={16} strokeWidth={1.8} aria-hidden />
      <input
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        placeholder={th.dataSearchFields}
        aria-label={th.dataSearchFields}
      />
    </div>
  );

  const dataList = (
    <div className="data-field-list report-data-list">
      {filteredTables.map((t) => {
        const open = !collapsed.has(t.id);
        const used = visual ? t.columns.some((c) => zonesWith(t.id, c.name).length > 0) : false;
        return (
          <section key={t.id} className="data-field-group">
            <button
              type="button"
              className="data-field-group-head"
              aria-expanded={open}
              onClick={() => {
                setCollapsed((prev) => {
                  const n = new Set(prev);
                  if (n.has(t.id)) n.delete(t.id);
                  else n.add(t.id);
                  return n;
                });
              }}
            >
              {open ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronRight size={16} strokeWidth={1.8} />}
              <span className={used ? "report-data-used" : undefined}>{t.name}</span>
              <span className="muted">{t.kind === "analysis" ? th.tableAnalysis : th.tableImport}</span>
            </button>
            {open && (
              <ul className="data-field-cols">
                {t.columns.map((c) => {
                  const on = visual ? zonesWith(t.id, c.name).length > 0 : false;
                  return (
                    <li key={c.name}>
                      <label
                        className="check-row report-data-col"
                        onPointerDown={(e) => beginFieldDrag(e, { tableId: t.id, column: c.name })}
                      >
                        <input type="checkbox" checked={on} disabled={busy} onChange={() => toggleData(t, c.name, c.kind)} />
                        <span>{c.name}</span>
                        {c.kind === "number" && <span className="report-data-kind" title={th.reportNumberCol}>Σ</span>}
                        {c.key && <span className="key-badge">{th.keyColumn}</span>}
                      </label>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>
        );
      })}
    </div>
  );

  if (pane === "data") {
    return (
      <div className="report-panel-body report-data-pane">
        {dataSearch}
        <p className="muted report-pane-hint">{visual ? th.reportTickHint : th.reportTickCreates}</p>
        {dataList}
      </div>
    );
  }

  return (
    <>
      <div className="report-tabs" role="tablist">
        {(
          [
            ["visual", th.reportTabVisual],
            ["detail", th.reportTabDetail],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            className={tab === id ? "selected" : undefined}
            onClick={() => onTab(id)}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="report-panel-body">
        {tab === "visual" && (
          <>
            <p className="report-panel-label">{th.visualType}</p>
            <div className="report-type-grid" role="group" aria-label={th.visualType}>
              {ALL_TYPES.map((t) => {
                const Icon = TYPE_ICONS[t];
                const selected = visual?.type === t;
                return (
                  <button
                    key={t}
                    type="button"
                    className={`report-type-btn${selected ? " selected" : ""}`}
                    aria-label={th.visualTypes[t]}
                    title={th.visualTypes[t]}
                    disabled={busy}
                    onClick={() => {
                      if (visual) void patch({ type: t });
                      else onCreateType(t);
                    }}
                  >
                    <Icon size={18} strokeWidth={1.8} aria-hidden />
                  </button>
                );
              })}
            </div>

            {!visual ? (
              <p className="muted">{th.reportPickOrCreate}</p>
            ) : (
              <>
                <div className="report-subtabs" role="tablist">
                  <button type="button" role="tab" className={sub === "fields" ? "selected" : undefined} aria-selected={sub === "fields"} onClick={() => setSub("fields")}>
                    {th.reportSubFields}
                  </button>
                  <button type="button" role="tab" className={sub === "format" ? "selected" : undefined} aria-selected={sub === "format"} onClick={() => setSub("format")}>
                    {th.reportSubFormat}
                  </button>
                </div>

                {sub === "fields" && (
                  <div className="report-field-zones">
                    {zones.map((z) => {
                      const chips = readList(fields, z.id);
                      return (
                        <div
                          key={z.id}
                          className="report-zone"
                          data-field-zone={z.id}
                        >
                          <div className="report-zone-label">{z.label}</div>
                          <div className="report-zone-chips">
                            {chips.map((c) => (
                              <span key={c} className="report-chip">
                                <span title={c}>{fieldChipLabel(c, metaOf(fields)[`${z.id}:${c}`]?.bucket as string | undefined)}</span>
                                <button
                                  type="button"
                                  className="icon-btn"
                                  aria-label={th.reportChipMenu}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    setMenu(menu?.field === c && menu.zone === z.id ? null : { zone: z.id, field: c });
                                  }}
                                >
                                  <MoreHorizontal size={14} strokeWidth={1.8} />
                                </button>
                                {menu?.zone === z.id && menu.field === c && (
                                  <span className="report-chip-menu" role="menu">
                                    {(z.id === "rows" || z.id === "cols" || z.id === "x") && (
                                      <>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "day" })}>{th.reportBucketDay}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "week" })}>{th.reportBucketWeek}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "month" })}>{th.reportBucketMonth}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "quarter" })}>{th.reportBucketQuarter}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "year" })}>{th.reportBucketYear}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { bucket: "" })}>{th.reportBucketNone}</button>
                                        {z.multi && (
                                          <button type="button" role="menuitem" onClick={() => splitDateHierarchy(z.id, c)}>{th.reportDateHierarchy}</button>
                                        )}
                                      </>
                                    )}
                                    {(z.id === "values" || z.id === "measure" || z.id === "y") && (
                                      <>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { agg: "count" })}>{th.reportAggCount}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { agg: "sum" })}>{th.reportAggSum}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { agg: "avg" })}>{th.reportAggAvg}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { showAs: "" })}>{th.reportShowAsNumber}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { showAs: "pct_grand" })}>{th.reportShowAsPctGrand}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { showAs: "pct_row" })}>{th.reportShowAsPctRow}</button>
                                        <button type="button" role="menuitem" onClick={() => setChipMeta(z.id, c, { showAs: "pct_col" })}>{th.reportShowAsPctCol}</button>
                                      </>
                                    )}
                                    <button type="button" role="menuitem" onClick={() => removeField(z.id, c, z.multi)}>
                                      {th.reportRemoveField}
                                    </button>
                                  </span>
                                )}
                              </span>
                            ))}
                            {chips.length === 0 && <span className="report-zone-empty">{th.reportDropHint}</span>}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}

                {sub === "format" && (
                  <div className="report-format">
                    <button
                      type="button"
                      className="report-fold-head"
                      aria-expanded={fmtOpen.general}
                      onClick={() => setFmtOpen((s) => ({ ...s, general: !s.general }))}
                    >
                      {fmtOpen.general ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronRight size={16} strokeWidth={1.8} />}
                      {th.reportFormatGeneral}
                    </button>
                    {fmtOpen.general && (
                      <div className="report-fold-body">
                        <label className="field">
                          <span className="field-label">{th.visualTitle}</span>
                          <input
                            className="input"
                            value={titleDraft}
                            disabled={busy}
                            onChange={(e) => setTitleDraft(e.target.value)}
                            onBlur={() => {
                              const t = titleDraft.trim();
                              if (t && t !== visual.title) void patch({ title: t });
                              else setTitleDraft(visual.title);
                            }}
                          />
                        </label>
                        <label className="check-row">
                          <input
                            type="checkbox"
                            checked={format.showTitle !== false}
                            onChange={(e) => setFormat("showTitle", e.target.checked)}
                          />
                          <span>{th.reportShowTitle}</span>
                        </label>
                        <label className="check-row">
                          <input
                            type="checkbox"
                            checked={format.border !== false}
                            onChange={(e) => setFormat("border", e.target.checked)}
                          />
                          <span>{th.reportShowBorder}</span>
                        </label>
                        <p className="report-panel-label">{th.visualPosition}</p>
                        <p className="mono muted">
                          x={Math.round(visual.x)} y={Math.round(visual.y)} · {Math.round(visual.w)}×{Math.round(visual.h)}
                        </p>
                      </div>
                    )}

                    <button
                      type="button"
                      className="report-fold-head"
                      aria-expanded={fmtOpen.type}
                      onClick={() => setFmtOpen((s) => ({ ...s, type: !s.type }))}
                    >
                      {fmtOpen.type ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronRight size={16} strokeWidth={1.8} />}
                      {th.visualTypes[visual.type]}
                    </button>
                    {fmtOpen.type && (
                      <div className="report-fold-body">
                        {(visual.type === "pivot" || visual.type === "table") && (
                          <>
                            <label className="check-row">
                              <input type="checkbox" checked={!!format.heat} onChange={(e) => setFormat("heat", e.target.checked)} />
                              <span>Heatmap</span>
                            </label>
                            <label className="field">
                              <span className="field-label">{th.reportPivotStyle}</span>
                              <select
                                className="select"
                                value={String(format.style ?? "green")}
                                onChange={(e) => setFormat("style", e.target.value)}
                              >
                                <option value="green">{th.reportStyleGreen}</option>
                                <option value="blue">{th.reportStyleBlue}</option>
                                <option value="gray">{th.reportStyleGray}</option>
                                <option value="orange">{th.reportStyleOrange}</option>
                              </select>
                            </label>
                            <label className="field">
                              <span className="field-label">{th.reportPivotLayout}</span>
                              <select
                                className="select"
                                value={String(format.layout ?? "tabular")}
                                onChange={(e) => setFormat("layout", e.target.value)}
                              >
                                <option value="compact">{th.reportLayoutCompact}</option>
                                <option value="tabular">{th.reportLayoutTabular}</option>
                                <option value="classic">{th.reportLayoutClassic}</option>
                              </select>
                            </label>
                          </>
                        )}
                        {visual.type === "card" && (
                          <label className="field">
                            <span className="field-label">{th.reportCardValue}</span>
                            <input
                              className="input"
                              value={String(format.value ?? "")}
                              onChange={(e) => setFormat("value", e.target.value)}
                            />
                          </label>
                        )}
                        {(visual.type === "bar" || visual.type === "stacked_bar" || visual.type === "line" || visual.type === "donut") && (
                          <>
                            <label className="check-row">
                              <input type="checkbox" checked={format.dataLabels === true} onChange={(e) => setFormat("dataLabels", e.target.checked)} />
                              <span>{th.reportDataLabels}</span>
                            </label>
                            <label className="check-row">
                              <input type="checkbox" checked={format.grid !== false} onChange={(e) => setFormat("grid", e.target.checked)} />
                              <span>{th.reportGrid}</span>
                            </label>
                          </>
                        )}
                        {visual.type === "slicer" && (
                          <label className="field">
                            <span className="field-label">{th.reportSlicerMode}</span>
                            <select
                              className="select"
                              value={String(format.slicerMode ?? "list")}
                              onChange={(e) => setFormat("slicerMode", e.target.value)}
                            >
                              <option value="list">{th.reportSlicerList}</option>
                              <option value="buttons">{th.reportSlicerButtons}</option>
                              <option value="date">{th.reportSlicerDate}</option>
                            </select>
                          </label>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </>
            )}
          </>
        )}

        {tab === "data" && (
          <>
            <div className="data-field-search">
              <Search size={16} strokeWidth={1.8} aria-hidden />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={th.dataSearchFields}
                aria-label={th.dataSearchFields}
              />
            </div>
            <p className="muted" style={{ fontSize: 12 }}>{visual ? th.reportTickHint : th.reportTickCreates}</p>
            {dataList}
          </>
        )}

        {tab === "detail" && (
          drill ? (
            <div className="report-drill">
              <div className="report-drill-head">
                <strong>{drill.label}</strong>
                <button type="button" className="icon-btn" aria-label={th.close} onClick={onClearDrill}>
                  <X size={16} strokeWidth={1.8} />
                </button>
              </div>
              <p className="muted">{th.reportDrillCount.replace("{n}", String(drill.count))}</p>
              <ul className="report-drill-list">
                {drill.tickets.map((t) => (
                  <li key={t.id}>
                    <span className="mono">{t.id}</span>
                    <span className="muted">{t.date}</span>
                    <span>{t.text}</span>
                  </li>
                ))}
              </ul>
              <button type="button" className="btn" onClick={onOpenData}>
                {th.reportOpenInData}
              </button>
            </div>
          ) : (
            <p className="muted">{th.reportDrillEmpty}</p>
          )
        )}
      </div>
    </>
  );
}

export function mockDrillFromPivotCell(service: string, value: number): ReportDrillInfo {
  return {
    label: service,
    count: value,
    tickets: [
      { id: "INC0102341", date: "02/10/2569", text: `${service} — เน็ตหลุดช่วงค่ำ` },
      { id: "INC0102348", date: "05/10/2569", text: `${service} — สัญญาณอ่อนในอาคาร` },
      { id: "INC0102355", date: "08/10/2569", text: `${service} — รีเซ็ตแล้วไม่หาย` },
    ].slice(0, Math.min(3, Math.max(1, Math.ceil(value / 100)))),
  };
}
