import type {
  PivotDimV2,
  PivotFilterV2,
  PivotMeasureV2,
  PivotNodeV2,
  PivotQueryV2,
  PivotV2Result,
  ReportFieldMeta,
  ReportVisual,
} from "./types";

function asStringList(raw: unknown): string[] {
  if (Array.isArray(raw)) return raw.map(String).filter((s) => s.trim());
  if (typeof raw === "string" && raw.trim()) return [raw.trim()];
  return [];
}

function readMeta(fields: Record<string, unknown>, zone: string, column: string): ReportFieldMeta {
  const root = fields.meta;
  if (!root || typeof root !== "object") return {};
  const key = `${zone}:${column}`;
  const hit = (root as Record<string, unknown>)[key];
  if (!hit || typeof hit !== "object") return {};
  return hit as ReportFieldMeta;
}

const DATE_PARTS = ["year", "quarter", "month", "week", "day"] as const;
export type DatePart = (typeof DATE_PARTS)[number];

/** "CreateDate@month" = the CreateDate column grouped by month, so one date column can sit in
 *  a zone several times (ปี › เดือน › วัน). A plain name has no part. */
export function splitDatePart(name: string): { column: string; part: DatePart | null } {
  const at = name.lastIndexOf("@");
  if (at > 0) {
    const part = name.slice(at + 1) as DatePart;
    if (DATE_PARTS.includes(part)) return { column: name.slice(0, at), part };
  }
  return { column: name, part: null };
}

const PART_LABEL: Record<DatePart, string> = { year: "ปี", quarter: "ไตรมาส", month: "เดือน", week: "สัปดาห์", day: "วัน" };

/** Chip text: "CreateDate (เดือน)" for a date part or a bucketed chip. */
export function fieldChipLabel(name: string, bucket?: string | null): string {
  const { column, part } = splitDatePart(name);
  const b = (bucket || part) as DatePart | null;
  return b && PART_LABEL[b] ? `${column} (${PART_LABEL[b]})` : column;
}

function toDim(name: string, zone: string, fields: Record<string, unknown>, tableId: string): PivotDimV2 {
  const meta = readMeta(fields, zone, name);
  const { column, part } = splitDatePart(name);
  return {
    column,
    tableId: meta.tableId ?? tableId,
    bucket: meta.bucket || part || null,
  };
}

function toMeasure(raw: string, fields: Record<string, unknown>, tableId: string, zone = "values", metaColumn = raw): PivotMeasureV2 {
  const meta = readMeta(fields, zone, metaColumn);
  const low = raw.toLowerCase();
  if (low === "count" || low === "นับ" || meta.agg === "count") {
    return { column: meta.agg === "count" ? "" : "", agg: "count", showAs: meta.showAs ?? "", tableId };
  }
  if (low.startsWith("sum:") || low.startsWith("ผลรวม:")) {
    return { column: raw.split(":").slice(1).join(":") || raw, agg: "sum", showAs: meta.showAs ?? "", tableId: meta.tableId ?? tableId };
  }
  if (low.startsWith("avg:") || low.startsWith("เฉลี่ย:")) {
    return { column: raw.split(":").slice(1).join(":") || raw, agg: "avg", showAs: meta.showAs ?? "", tableId: meta.tableId ?? tableId };
  }
  return {
    column: meta.agg && meta.agg !== "count" ? raw : raw === "count" ? "" : raw,
    agg: meta.agg ?? (raw === "count" ? "count" : "count"),
    showAs: meta.showAs ?? "",
    tableId: meta.tableId ?? tableId,
  };
}

/** Build a pivot query from a visual's fieldsJson, or null when incomplete. */
export function visualToPivotQuery(
  visual: ReportVisual,
  extraFilters: PivotFilterV2[] = [],
): PivotQueryV2 | null {
  const fields = visual.fieldsJson ?? {};
  const tableId = typeof fields.table === "string" ? fields.table.trim() : "";
  if (!tableId) return null;

  const rowNames = asStringList(fields.rows);
  const colNames = asStringList(fields.cols);
  const valueNames = asStringList(fields.values);
  const filterNames = asStringList(fields.filters);

  // Charts / card reuse: x → rows, y/measure → values, legend → cols
  const x = typeof fields.x === "string" ? fields.x.trim() : "";
  const y = typeof fields.y === "string" ? fields.y.trim() : "";
  const measure = typeof fields.measure === "string" ? fields.measure.trim() : "";
  const legend = typeof fields.legend === "string" ? fields.legend.trim() : "";

  const rows: PivotDimV2[] = rowNames.length
    ? rowNames.map((c) => toDim(c, "rows", fields, tableId))
    : x ? [toDim(x, "x", fields, tableId)] : [];
  const cols: PivotDimV2[] = colNames.length
    ? colNames.map((c) => toDim(c, "cols", fields, tableId))
    : legend ? [toDim(legend, "legend", fields, tableId)] : [];
  let values: PivotMeasureV2[];
  if (valueNames.length) {
    values = valueNames.map((v) => toMeasure(v, fields, tableId));
  } else if (y) {
    values = [toMeasure(y === "count" ? "count" : `sum:${y}`, fields, tableId, "y", y)];
  } else if (measure) {
    values = [toMeasure(measure === "count" ? "count" : measure, fields, tableId, "measure", measure)];
  } else if (visual.type === "pivot" || visual.type === "card" || visual.type === "bar" || visual.type === "stacked_bar" || visual.type === "line" || visual.type === "donut") {
    values = [{ column: "", agg: "count", showAs: "", tableId }];
  } else {
    return null;
  }

  if (!rows.length && visual.type === "pivot") return null;

  const filters: PivotFilterV2[] = [
    ...filterNames.map((c) => ({ column: c, tableId: readMeta(fields, "filters", c).tableId ?? tableId, values: [] as string[] })),
    ...extraFilters.filter((f) => f.values.length > 0),
  ];

  return { tableId, rows, cols, values, filters };
}

function cellKey(parts: string[]): string {
  return parts.join("\u0001");
}

function bucketValue(raw: string, bucket: string | null | undefined): string {
  if (!bucket || !raw.trim()) return raw.trim() || "(ว่าง)";
  // Accept ISO yyyy-mm-dd or dd/mm/yyyy (พ.ศ. or ค.ศ.)
  let y = 0;
  let m = 0;
  let d = 0;
  const iso = raw.match(/^(\d{4})-(\d{2})-(\d{2})/);
  const th = raw.match(/^(\d{1,2})\/(\d{1,2})\/(\d{4})/);
  if (iso) {
    y = Number(iso[1]);
    m = Number(iso[2]);
    d = Number(iso[3]);
  } else if (th) {
    d = Number(th[1]);
    m = Number(th[2]);
    y = Number(th[3]);
    if (y > 2400) y -= 543;
  } else {
    return raw;
  }
  if (bucket === "year") return String(y);
  if (bucket === "quarter") return `${y}-Q${Math.ceil(m / 3)}`;
  if (bucket === "month") return `${y}-${String(m).padStart(2, "0")}`;
  if (bucket === "day") return `${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
  if (bucket === "week") {
    const dt = new Date(Date.UTC(y, m - 1, d));
    const day = dt.getUTCDay() || 7;
    dt.setUTCDate(dt.getUTCDate() + 4 - day);
    const yearStart = new Date(Date.UTC(dt.getUTCFullYear(), 0, 1));
    const week = Math.ceil((((dt.getTime() - yearStart.getTime()) / 86400000) + 1) / 7);
    return `${dt.getUTCFullYear()}-W${String(week).padStart(2, "0")}`;
  }
  return raw;
}

function dimOf(row: Record<string, string>, dim: PivotDimV2): string {
  const raw = row[dim.column] ?? "";
  const v = bucketValue(raw, dim.bucket);
  return v.trim() ? v : "(ว่าง)";
}

/** In-memory pivot for mock mode (mirrors the Rust engine at a small scale). */
export function pivotRowsLocal(rows: Record<string, string>[], q: PivotQueryV2): PivotV2Result {
  let data = rows;
  for (const f of q.filters) {
    if (!f.values.length) continue;
    const want = new Set(f.values.map((v) => (v === "(ว่าง)" ? "" : v)));
    data = data.filter((r) => want.has((r[f.column] ?? "").trim()));
  }

  const rowDims = q.rows;
  const colDims = q.cols;
  const measures = q.values.length
    ? q.values
    : [{ column: "", agg: "count", showAs: "", tableId: q.tableId }];

  type Agg = { sum: number[]; count: number[] };
  const cells = new Map<string, Agg>();
  const finestRows: string[][] = [];
  const finestCols: string[][] = [];
  const seenR = new Set<string>();
  const seenC = new Set<string>();

  const bump = (rk: string[], ck: string[], row: Record<string, string>) => {
    const key = cellKey([...rk, "|", ...ck]);
    let cell = cells.get(key);
    if (!cell) {
      cell = { sum: measures.map(() => 0), count: measures.map(() => 0) };
      cells.set(key, cell);
    }
    measures.forEach((m, i) => {
      if (m.agg === "sum" || m.agg === "avg") {
        const n = Number(String(row[m.column] ?? "").replace(/,/g, ""));
        if (Number.isFinite(n)) {
          cell!.sum[i] += n;
          cell!.count[i] += 1;
        }
      } else {
        cell!.sum[i] += 1;
        cell!.count[i] += 1;
      }
    });
  };

  for (const row of data) {
    const rk = rowDims.map((d) => dimOf(row, d));
    const ck = colDims.map((d) => dimOf(row, d));
    // All prefixes including empty for totals
    for (let rd = 0; rd <= rk.length; rd++) {
      for (let cd = 0; cd <= ck.length; cd++) {
        bump(rk.slice(0, rd), ck.slice(0, cd), row);
      }
    }
    if (rk.length) {
      const k = cellKey(rk);
      if (!seenR.has(k)) {
        seenR.add(k);
        finestRows.push(rk);
      }
    }
    if (ck.length) {
      const k = cellKey(ck);
      if (!seenC.has(k)) {
        seenC.add(k);
        finestCols.push(ck);
      }
    }
  }

  finestRows.sort((a, b) => a.join("\0").localeCompare(b.join("\0"), "th"));
  finestCols.sort((a, b) => a.join("\0").localeCompare(b.join("\0"), "th"));
  const colKeys = colDims.length ? finestCols : [["รวม"]];

  const rawAt = (rk: string[], ck: string[]): number[] => {
    const key = cellKey([...rk, "|", ...(colDims.length ? ck : [])]);
    const cell = cells.get(key);
    if (!cell) return measures.map(() => 0);
    return measures.map((m, i) => (m.agg === "avg" ? (cell.count[i] ? cell.sum[i] / cell.count[i] : 0) : cell.sum[i]));
  };

  const grandRaw = rawAt([], []);
  const colTotalsRaw = colKeys.map((ck) => rawAt([], ck));

  const show = (m: PivotMeasureV2, raw: number, grand: number, colTot: number, rowTot: number): number => {
    const s = (m.showAs ?? "").toLowerCase();
    if (s === "pct_grand" || s === "pct_of_grand") return grand ? (raw / grand) * 100 : 0;
    if (s === "pct_row" || s === "pct_of_row") return rowTot ? (raw / rowTot) * 100 : 0;
    if (s === "pct_col" || s === "pct_of_col") return colTot ? (raw / colTot) * 100 : 0;
    return Math.round(raw * 1e6) / 1e6;
  };

  const buildLevel = (prefix: string[], depth: number): PivotNodeV2[] => {
    if (depth >= rowDims.length) return [];
    const keys = new Set<string>();
    for (const fr of finestRows) {
      if (prefix.every((p, i) => fr[i] === p)) keys.add(fr[depth]);
    }
    return [...keys].sort((a, b) => a.localeCompare(b, "th")).map((key) => {
      const path = [...prefix, key];
      const rowTotRaw = rawAt(path, []);
      const values: number[] = [];
      const totals: number[] = [];
      colKeys.forEach((ck, ci) => {
        const raw = rawAt(path, ck);
        measures.forEach((m, mi) => {
          values.push(show(m, raw[mi], grandRaw[mi], colTotalsRaw[ci][mi], rowTotRaw[mi]));
        });
      });
      measures.forEach((m, mi) => {
        totals.push(show(m, rowTotRaw[mi], grandRaw[mi], grandRaw[mi], rowTotRaw[mi]));
      });
      return {
        key,
        values,
        totals,
        children: buildLevel(path, depth + 1),
      };
    });
  };

  const tree = rowDims.length
    ? buildLevel([], 0)
    : [{
        key: "รวม",
        values: colKeys.flatMap((ck, ci) => {
          const raw = rawAt([], ck);
          return measures.map((m, mi) => show(m, raw[mi], grandRaw[mi], colTotalsRaw[ci][mi], grandRaw[mi]));
        }),
        totals: measures.map((m, mi) => show(m, grandRaw[mi], grandRaw[mi], grandRaw[mi], grandRaw[mi])),
        children: [],
      }];

  const colTotals = colTotalsRaw.map((raw, ci) =>
    measures.map((m, mi) => show(m, raw[mi], grandRaw[mi], colTotalsRaw[ci][mi], grandRaw[mi])),
  );
  const grand = measures.map((m, mi) => {
    const s = (m.showAs ?? "").toLowerCase();
    if (s.startsWith("pct")) return grandRaw[mi] ? 100 : 0;
    return Math.round(grandRaw[mi] * 1e6) / 1e6;
  });

  return {
    colKeys,
    measures: measures.map((m) => (m.agg === "count" ? "นับ" : `${m.agg}:${m.column}`)),
    rows: tree,
    colTotals,
    grand,
  };
}

export function fmtPivotNum(n: number, showAs?: string): string {
  if (!Number.isFinite(n)) return "—";
  if ((showAs ?? "").toLowerCase().startsWith("pct")) return `${n.toFixed(1)}%`;
  if (Math.abs(n - Math.round(n)) < 1e-9) return Math.round(n).toLocaleString("th-TH");
  return n.toLocaleString("th-TH", { maximumFractionDigits: 2 });
}
