import { useEffect, useState } from "react";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import { fmtPivotNum, visualToPivotQuery } from "../lib/reportPivot";
import type { PivotFilterV2, PivotNodeV2, PivotV2Result, ReportVisual } from "../lib/types";

function heatClass(v: number, max: number): string | undefined {
  if (max <= 0) return undefined;
  const t = v / max;
  if (t >= 0.75) return "heat heat-3";
  if (t >= 0.45) return "heat heat-2";
  if (t >= 0.15) return "heat heat-1";
  return undefined;
}

function flattenLeaves(nodes: PivotNodeV2[], path: string[] = []): { path: string[]; node: PivotNodeV2 }[] {
  const out: { path: string[]; node: PivotNodeV2 }[] = [];
  for (const n of nodes) {
    const p = [...path, n.key];
    if (!n.children.length) out.push({ path: p, node: n });
    else out.push(...flattenLeaves(n.children, p));
  }
  return out;
}

export function ReportPivotVisual({
  visual,
  crossFilters = [],
  onCell,
}: {
  visual: ReportVisual;
  crossFilters?: PivotFilterV2[];
  onCell?: (label: string, count: number) => void;
}) {
  const [data, setData] = useState<PivotV2Result | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const heat = !!visual.formatJson.heat;
  const query = visualToPivotQuery(visual, crossFilters);

  useEffect(() => {
    let cancelled = false;
    if (!query) {
      setData(null);
      setErr(null);
      return;
    }
    setLoading(true);
    setErr(null);
    void api.pivotQueryV2(query).then(
      (r) => {
        if (!cancelled) {
          setData(r);
          setLoading(false);
        }
      },
      (e) => {
        if (!cancelled) {
          setErr(errMsg(e));
          setData(null);
          setLoading(false);
        }
      },
    );
    return () => {
      cancelled = true;
    };
  }, [visual.id, JSON.stringify(visual.fieldsJson), JSON.stringify(crossFilters)]);

  if (!query) {
    return <p className="muted">{th.reportPivotNeedFields}</p>;
  }
  if (loading && !data) {
    return <p className="muted">{th.reportPivotLoading}</p>;
  }
  if (err) {
    return <p className="muted">{err}</p>;
  }
  if (!data || (!data.rows.length && !data.grand.some((g) => g > 0))) {
    return <p className="muted">{th.reportPivotEmpty}</p>;
  }

  const nMeas = Math.max(1, data.measures.length);
  const leaves = flattenLeaves(data.rows);
  const maxCell = Math.max(
    1,
    ...leaves.flatMap(({ node }) => node.values),
    ...data.grand,
  );

  return (
    <table className={`vis-mini-pivot${heat ? " heat-on" : ""}`}>
      <thead>
        <tr>
          <th scope="col">{/* row labels */}</th>
          {data.colKeys.map((ck, i) => (
            <th key={`c-${i}`} scope="col" colSpan={nMeas}>
              {ck.join(" › ") || "รวม"}
            </th>
          ))}
        </tr>
        {nMeas > 1 && (
          <tr>
            <th scope="col" />
            {data.colKeys.flatMap((_, ci) =>
              data.measures.map((m, mi) => (
                <th key={`m-${ci}-${mi}`} scope="col">{m}</th>
              )),
            )}
          </tr>
        )}
      </thead>
      <tbody>
        {leaves.map(({ path, node }) => (
          <tr key={path.join("›")}>
            <th scope="row">{path.join(" › ")}</th>
            {data.colKeys.map((ck, ci) =>
              data.measures.map((m, mi) => {
                const idx = ci * nMeas + mi;
                const val = node.values[idx] ?? 0;
                const cls = heat ? heatClass(val, maxCell) : undefined;
                return (
                  <td key={`${ci}-${mi}`} className={cls}>
                    <button
                      type="button"
                      className="vis-cell-btn"
                      onPointerDown={(e) => e.stopPropagation()}
                      onClick={(e) => {
                        e.stopPropagation();
                        onCell?.([...path, ...ck].filter(Boolean).join(" › ") || m, val);
                      }}
                    >
                      {fmtPivotNum(val, visual.fieldsJson.meta ? undefined : undefined)}
                    </button>
                  </td>
                );
              }),
            )}
          </tr>
        ))}
        <tr className="vis-pivot-total">
          <th scope="row">รวม</th>
          {data.colTotals.map((tot, ci) =>
            tot.map((val, mi) => (
              <td key={`t-${ci}-${mi}`}>
                <button
                  type="button"
                  className="vis-cell-btn"
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={(e) => {
                    e.stopPropagation();
                    onCell?.(data.colKeys[ci]?.join(" › ") || "รวม", val);
                  }}
                >
                  {fmtPivotNum(val)}
                </button>
              </td>
            )),
          )}
        </tr>
      </tbody>
    </table>
  );
}

export function ReportSlicerVisual({
  visual,
  selected,
  onChange,
}: {
  visual: ReportVisual;
  selected: string[];
  onChange: (values: string[]) => void;
}) {
  const [opts, setOpts] = useState<string[]>([]);
  const field = typeof visual.fieldsJson.field === "string" ? visual.fieldsJson.field : "";
  const tableId = typeof visual.fieldsJson.table === "string" ? visual.fieldsJson.table : "";

  useEffect(() => {
    let cancelled = false;
    if (!field || !tableId) {
      setOpts([]);
      return;
    }
    void api.queryDocTable({ tableId, columns: [field], offset: 0, limit: 5000 }).then(
      (page) => {
        if (cancelled) return;
        const set = new Set<string>();
        for (const r of page.rows) {
          const v = (r[field] ?? "").trim() || "(ว่าง)";
          set.add(v);
        }
        setOpts([...set].sort((a, b) => a.localeCompare(b, "th")));
      },
      () => { if (!cancelled) setOpts([]); },
    );
    return () => { cancelled = true; };
  }, [field, tableId]);

  if (!field) return <p className="muted">{th.reportSlicerEmpty}</p>;

  const mode = typeof visual.formatJson.slicerMode === "string" ? visual.formatJson.slicerMode : "list";
  const toggle = (v: string) => {
    if (selected.includes(v)) onChange(selected.filter((x) => x !== v));
    else onChange([...selected, v]);
  };

  return (
    <div className={`vis-slicer mode-${mode}`}>
      <button
        type="button"
        className={`vis-slicer-opt${!selected.length ? " on" : ""}`}
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => { e.stopPropagation(); onChange([]); }}
      >
        {th.reportSlicerAll}
      </button>
      {opts.map((o) => (
        <button
          key={o}
          type="button"
          className={`vis-slicer-opt${selected.includes(o) ? " on" : ""}`}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => { e.stopPropagation(); toggle(o); }}
        >
          {o}
        </button>
      ))}
    </div>
  );
}

/** Compact bar/donut/card body driven by the same pivot query. */
export function ReportChartVisual({
  visual,
  crossFilters = [],
  onSlice,
}: {
  visual: ReportVisual;
  crossFilters?: PivotFilterV2[];
  onSlice?: (label: string, count: number) => void;
}) {
  const [data, setData] = useState<PivotV2Result | null>(null);
  const query = visualToPivotQuery(visual, crossFilters);

  useEffect(() => {
    let cancelled = false;
    if (!query) {
      setData(null);
      return;
    }
    void api.pivotQueryV2(query).then(
      (r) => { if (!cancelled) setData(r); },
      () => { if (!cancelled) setData(null); },
    );
    return () => { cancelled = true; };
  }, [visual.id, JSON.stringify(visual.fieldsJson), JSON.stringify(crossFilters)]);

  if (!query) return <p className="muted">{th.reportPivotNeedFields}</p>;
  if (!data) return <p className="muted">{th.reportPivotLoading}</p>;

  if (visual.type === "card") {
    const v = data.grand[0] ?? 0;
    return <div className="vis-card-value">{fmtPivotNum(v)}</div>;
  }

  const leaves = flattenLeaves(data.rows);
  let items = leaves.map(({ path, node }) => ({
    label: path.join(" › "),
    value: node.totals[0] ?? node.values[0] ?? 0,
  }));
  // Donut/bar with only a legend (cols) and no row dims — use column keys.
  if (items.length <= 1 && data.colKeys.length > 1) {
    const node = leaves[0]?.node;
    const nMeas = Math.max(1, data.measures.length);
    items = data.colKeys.map((ck, ci) => ({
      label: ck.join(" › "),
      value: node?.values[ci * nMeas] ?? data.colTotals[ci]?.[0] ?? 0,
    }));
  }
  const max = Math.max(1, ...items.map((i) => i.value));

  if (visual.type === "donut") {
    const total = items.reduce((s, i) => s + i.value, 0) || 1;
    let acc = 0;
    const stops = items.slice(0, 8).map((it, i) => {
      const start = (acc / total) * 360;
      acc += it.value;
      const end = (acc / total) * 360;
      const hue = (i * 47) % 360;
      return `hsl(${hue} 42% 48%) ${start}deg ${end}deg`;
    });
    return (
      <div className="vis-donut-wrap">
        <div
          className="vis-donut"
          style={{ background: `conic-gradient(${stops.join(", ")})` }}
          aria-hidden
        />
        <ul className="vis-donut-legend">
          {items.slice(0, 6).map((it) => (
            <li key={it.label}>
              <button type="button" className="vis-cell-btn" onPointerDown={(e) => e.stopPropagation()} onClick={(e) => { e.stopPropagation(); onSlice?.(it.label, it.value); }}>
                {it.label} · {fmtPivotNum(it.value)}
              </button>
            </li>
          ))}
        </ul>
      </div>
    );
  }

  return (
    <div className={`vis-bars${visual.type === "stacked_bar" ? " stacked" : ""}${visual.type === "line" ? " line" : ""}`}>
      {items.slice(0, 12).map((it) => (
        <button
          key={it.label}
          type="button"
          className="vis-bar-row"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => { e.stopPropagation(); onSlice?.(it.label, it.value); }}
          aria-label={`${it.label} ${fmtPivotNum(it.value)}`}
        >
          <span className="vis-bar-label">{it.label}</span>
          <span className="vis-bar-track">
            <span className="vis-bar-fill" style={{ width: `${(it.value / max) * 100}%` }} />
          </span>
          <span className="vis-bar-val">{fmtPivotNum(it.value)}</span>
        </button>
      ))}
      {!items.length && <p className="muted">{th.reportPivotEmpty}</p>}
    </div>
  );
}
