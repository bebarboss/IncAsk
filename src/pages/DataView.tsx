import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Search } from "lucide-react";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { DocTablePage, DocTableSummary } from "../lib/types";

const PAGE = 80;

export default function DataView() {
  const [tables, setTables] = useState<DocTableSummary[]>([]);
  const [tableId, setTableId] = useState<string | null>(null);
  const [panelSearch, setPanelSearch] = useState("");
  const [dataSearch, setDataSearch] = useState("");
  const [visibleCols, setVisibleCols] = useState<Set<string>>(new Set());
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<DocTablePage | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [collapsedTables, setCollapsedTables] = useState<Set<string>>(new Set());

  useEffect(() => {
    api.listDocTables()
      .then((t) => {
        setTables(t);
        const first = t[0]?.id ?? null;
        setTableId(first);
        if (first) {
          const cols = t[0].columns.filter((c) => !c.hidden).map((c) => c.name);
          setVisibleCols(new Set(cols));
        }
      })
      .catch((e) => setErr(errMsg(e)));
  }, []);

  const loadPage = useCallback(async () => {
    if (!tableId) return;
    setLoading(true);
    setErr(null);
    try {
      const q = await api.queryDocTable({
        tableId,
        offset,
        limit: PAGE,
        search: dataSearch || undefined,
        columns: [...visibleCols],
      });
      setPage(q);
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setLoading(false);
    }
  }, [tableId, offset, dataSearch, visibleCols]);

  useEffect(() => {
    void loadPage();
  }, [loadPage]);

  useEffect(() => {
    setOffset(0);
  }, [tableId, dataSearch, visibleCols]);

  const filteredPanelTables = useMemo(() => {
    const q = panelSearch.trim().toLowerCase();
    if (!q) return tables;
    return tables.filter(
      (t) =>
        t.name.toLowerCase().includes(q) ||
        t.columns.some((c) => c.name.toLowerCase().includes(q)),
    );
  }, [tables, panelSearch]);

  const toggleCol = (name: string) => {
    setVisibleCols((prev) => {
      const next = new Set(prev);
      if (next.has(name)) {
        if (next.size <= 1) return prev;
        next.delete(name);
      } else next.add(name);
      return next;
    });
  };

  const selectTable = (id: string) => {
    setTableId(id);
    const t = tables.find((x) => x.id === id);
    if (t) setVisibleCols(new Set(t.columns.filter((c) => !c.hidden).map((c) => c.name)));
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

        <div className="data-table-wrap" aria-busy={loading}>
          {page && page.columns.length > 0 ? (
            <table className="data-grid">
              <thead>
                <tr>
                  {page.columns.map((c) => (
                    <th key={c.name}>{c.name}</th>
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
                              checked={tableId === t.id && visibleCols.has(c.name)}
                              disabled={tableId !== t.id}
                              onChange={() => {
                                if (tableId !== t.id) selectTable(t.id);
                                toggleCol(c.name);
                              }}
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