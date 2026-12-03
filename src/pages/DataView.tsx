import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Download, Search, WrapText } from "lucide-react";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import { beginPointerDrag } from "../lib/fieldDrag";
import { useApp } from "../state";
import type { DocTablePage, DocTableSummary } from "../lib/types";

const PAGE = 80;

interface Field {
  tableId: string;
  col: string;
}

export default function DataView() {
  const [tables, setTables] = useState<DocTableSummary[]>([]);
  /** base table: the one whose rows are listed (others join to it along the model's lines) */
  const [tableId, setTableId] = useState<string | null>(null);
  /** ticked columns of any table, in order */
  const [fields, setFields] = useState<Field[]>([]);
  const [panelSearch, setPanelSearch] = useState("");
  const [dataSearch, setDataSearch] = useState("");
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<DocTablePage | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [collapsedTables, setCollapsedTables] = useState<Set<string>>(new Set());
  /** long text wraps onto new lines (default) or stays on one line */
  const [wrap, setWrap] = useState(true);
  const [exporting, setExporting] = useState(false);
  const app = useApp();

  useEffect(() => {
    api.listDocTables()
      .then((t) => {
        setTables(t);
        // start on the Analysis table if there is one (its rows = the classified tickets)
        const first = t.find((x) => x.kind === "analysis") ?? t[0];
        if (first) {
          setTableId(first.id);
          setFields(first.columns.filter((c) => !c.hidden).map((c) => ({ tableId: first.id, col: c.name })));
        }
      })
      .catch((e) => setErr(errMsg(e)));
  }, []);

  // names sent to the backend: own columns plain, other tables' as "<table>.<col>"
  const requested = useMemo(() => {
    const byId = new Map(tables.map((t) => [t.id, t]));
    return fields.map((f) => (f.tableId === tableId ? f.col : `${byId.get(f.tableId)?.name ?? f.tableId}.${f.col}`));
  }, [fields, tables, tableId]);

  const loadPage = useCallback(async () => {
    if (!tableId || requested.length === 0) {
      setPage(null);
      return;
    }
    setLoading(true);
    setErr(null);
    try {
      const q = await api.queryDocTable({
        tableId,
        offset,
        limit: PAGE,
        search: dataSearch || undefined,
        columns: requested,
      });
      setPage(q);
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setLoading(false);
    }
  }, [tableId, offset, dataSearch, requested]);

  useEffect(() => {
    void loadPage();
  }, [loadPage]);

  useEffect(() => {
    setOffset(0);
  }, [tableId, dataSearch, requested]);

  const filteredPanelTables = useMemo(() => {
    const q = panelSearch.trim().toLowerCase();
    if (!q) return tables;
    return tables.filter(
      (t) =>
        t.name.toLowerCase().includes(q) ||
        t.columns.some((c) => c.name.toLowerCase().includes(q)),
    );
  }, [tables, panelSearch]);

  const isOn = (tid: string, col: string) => fields.some((f) => f.tableId === tid && f.col === col);

  /** Tick / untick any table's column. The first ticked table becomes the base when there is none. */
  const toggleCol = (tid: string, col: string) => {
    setFields((prev) => {
      const next = prev.some((f) => f.tableId === tid && f.col === col)
        ? prev.filter((f) => !(f.tableId === tid && f.col === col))
        : [...prev, { tableId: tid, col }];
      // base = a table that still has ticked columns (keep the current one when it does)
      const tablesUsed = new Set(next.map((f) => f.tableId));
      if (!tableId || !tablesUsed.has(tableId)) setTableId(next[0]?.tableId ?? tableId);
      return next;
    });
  };

  /** Click a table name: list its rows with all of its columns (clears other tables' columns). */
  const selectTable = (id: string) => {
    setTableId(id);
    const t = tables.find((x) => x.id === id);
    if (t) setFields(t.columns.filter((c) => !c.hidden).map((c) => ({ tableId: id, col: c.name })));
  };

  const header = (name: string) => {
    const f = fields[requested.indexOf(name)];
    if (!f || f.tableId === tableId) return <>{name}</>;
    const t = tables.find((x) => x.id === f.tableId);
    return (
      <>
        {f.col}
        <span className="data-col-src">{t?.name}</span>
      </>
    );
  };
  const baseName = tables.find((t) => t.id === tableId)?.name ?? "";

  /** drag a header onto another: the column moves there (order = export order too) */
  const moveField = (from: number, to: number) => {
    if (from === to || from < 0 || to < 0) return;
    setFields((prev) => {
      const next = [...prev];
      const [f] = next.splice(from, 1);
      next.splice(to, 0, f);
      return next;
    });
  };

  const exportCsv = async () => {
    if (!tableId || requested.length === 0) return;
    const stamp = new Date().toISOString().slice(0, 10);
    const name = `${baseName.replace(/[\/:*?"<>|]/g, "_").slice(0, 80) || "ข้อมูล"}_${stamp}.csv`;
    const path = await api.pickSavePath(name, [{ name: "CSV", extensions: ["csv"] }]);
    if (!path) return;
    setExporting(true);
    try {
      const n = await api.exportDocTableCsv({ tableId, offset: 0, limit: 0, search: dataSearch || undefined, columns: requested }, path);
      app.toast(th.dataExported(n));
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setExporting(false);
    }
  };

  const total = page?.total ?? 0;
  const canPrev = offset > 0;
  const canNext = offset + PAGE < total;

  return (
    <div className="doc-view data-view">
      <div className="data-main">
        <header className="data-toolbar">
          <div className="data-search">
            <Search size={16} strokeWidth={1.8} aria-hidden />
            <input
              value={dataSearch}
              onChange={(e) => setDataSearch(e.target.value)}
              placeholder={th.dataSearchRows}
              aria-label={th.dataSearchRows}
            />
          </div>
          <div className="data-pager muted">
            {total.toLocaleString()} แถว · {offset + 1}–{Math.min(offset + PAGE, total)}
          </div>
          <button type="button" className={`btn${wrap ? " btn-on" : ""}`} aria-pressed={wrap} title={th.dataWrap} onClick={() => setWrap((w) => !w)}>
            <WrapText size={16} strokeWidth={1.8} aria-hidden /> {th.dataWrap}
          </button>
          <button type="button" className="btn" disabled={exporting || !page || requested.length === 0} title={th.dataExportHint} onClick={() => void exportCsv()}>
            <Download size={16} strokeWidth={1.8} aria-hidden /> {exporting ? th.dataExporting : th.dataExportCsv}
          </button>
          <div className="data-pager-btns">
            <button type="button" className="btn" disabled={!canPrev || loading} onClick={() => setOffset((o) => Math.max(0, o - PAGE))}>
              {th.back}
            </button>
            <button type="button" className="btn" disabled={!canNext || loading} onClick={() => setOffset((o) => o + PAGE)}>
              {th.next}
            </button>
          </div>
        </header>

        {err && <div className="banner err">{err}</div>}
        {page?.unlinked && page.unlinked.length > 0 && (
          <div className="banner warn">{th.dataUnlinked(page.unlinked.join(", "), baseName)}</div>
        )}

        <div className="data-table-wrap" aria-busy={loading}>
          {page && page.columns.length > 0 ? (
            <table className={`data-grid${wrap ? " wrap" : ""}`}>
              <thead>
                <tr>
                  {page.columns.map((c) => (
                    <th
                      key={c.name}
                      data-dv-col={c.name}
                      className="data-col-drag"
                      title={th.dataDragCol}
                      onPointerDown={(e) =>
                        beginPointerDrag(e, c.name, "th[data-dv-col]", (el) =>
                          moveField(requested.indexOf(c.name), requested.indexOf(el.dataset.dvCol ?? "")),
                        )
                      }
                    >
                      {header(c.name)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {page.rows.map((row, ri) => (
                  <tr key={ri}>
                    {page.columns.map((c) => (
                      <td key={c.name} title={row[c.name]}>
                        {row[c.name]}
                      </td>
                    ))}
                  </tr>
                ))}
                {!page.rows.length && (
                  <tr>
                    <td colSpan={page.columns.length} className="muted center">
                      {th.dataNoRows}
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          ) : (
            <p className="muted data-empty">{th.dataPickTable}</p>
          )}
        </div>
      </div>

      <aside className="data-field-panel">
        <h2 className="data-panel-title">{th.dataFieldPanel}</h2>
        <div className="data-field-search">
          <Search size={16} strokeWidth={1.8} aria-hidden />
          <input
            value={panelSearch}
            onChange={(e) => setPanelSearch(e.target.value)}
            placeholder={th.dataSearchFields}
            aria-label={th.dataSearchFields}
          />
        </div>
        <div className="data-field-list">
          {filteredPanelTables.map((t) => {
            const open = !collapsedTables.has(t.id);
            return (
              <section key={t.id} className="data-field-group">
                <button
                  type="button"
                  className="data-field-group-head"
                  aria-expanded={open}
                  onClick={() => {
                    setCollapsedTables((s) => {
                      const n = new Set(s);
                      if (n.has(t.id)) n.delete(t.id);
                      else n.add(t.id);
                      return n;
                    });
                  }}
                >
                  {open ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronRight size={16} strokeWidth={1.8} />}
                  <span
                    className={tableId === t.id ? "active" : undefined}
                    onClick={(e) => {
                      e.stopPropagation();
                      selectTable(t.id);
                    }}
                  >
                    {t.name}
                  </span>
                  <span className="muted">{t.kind === "analysis" ? th.tableAnalysis : th.tableImport}</span>
                  {tableId === t.id && fields.some((f) => f.tableId !== t.id) && <span className="data-base-badge">{th.dataBaseTable}</span>}
                </button>
                {open && (
                  <ul className="data-field-cols">
                    {t.columns
                      .filter((c) => !panelSearch || c.name.toLowerCase().includes(panelSearch.trim().toLowerCase()))
                      .map((c) => (
                        <li key={c.name}>
                          <label className="check-row">
                            <input
                              type="checkbox"
                              checked={isOn(t.id, c.name)}
                              onChange={() => toggleCol(t.id, c.name)}
                            />
                            <span>{c.name}</span>
                            {c.key && <span className="key-badge">{th.keyColumn}</span>}
                          </label>
                        </li>
                      ))}
                  </ul>
                )}
              </section>
            );
          })}
        </div>
      </aside>
    </div>
  );
}