// Settings of an Analysis table (SPEC_v2 §4.2): which columns the AI reads (several), which
// reference columns fill the result, extra columns the AI decides, and the team's instruction.
import { useEffect, useMemo, useState } from "react";
import { Plus, Search, Trash2 } from "lucide-react";
import { Modal } from "./ui";
import { MentionInput } from "./MentionInput";
import { th } from "../i18n/th";
import { api, errMsg } from "../lib/api";
import type { AnalysisDefJson, AnalysisDraft, DocTableSummary } from "../lib/types";

const CONF = "ความมั่นใจ";

/** Tick list of column names; keeps the table's column order. */
function ColumnPicks({
  columns,
  picked,
  onChange,
  searchable,
}: {
  columns: string[];
  picked: string[];
  onChange: (next: string[]) => void;
  searchable?: boolean;
}) {
  const [q, setQ] = useState("");
  const shown = q.trim() ? columns.filter((c) => c.toLowerCase().includes(q.trim().toLowerCase())) : columns;
  const toggle = (c: string) => {
    const on = picked.includes(c);
    const next = on ? picked.filter((x) => x !== c) : [...picked, c];
    onChange(columns.filter((x) => next.includes(x)));
  };
  return (
    <div className="an-picks">
      {searchable && columns.length > 12 && (
        <div className="data-field-search an-picks-search">
          <Search size={14} strokeWidth={1.8} aria-hidden />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={th.dataSearchFields} aria-label={th.dataSearchFields} />
        </div>
      )}
      <div className="an-picks-grid">
        {shown.map((c) => (
          <label key={c} className={`an-pick${picked.includes(c) ? " on" : ""}`}>
            <input type="checkbox" checked={picked.includes(c)} onChange={() => toggle(c)} />
            <span title={c}>{c}</span>
          </label>
        ))}
      </div>
      <div className="an-picks-count muted">{th.anPicked(picked.length)}</div>
    </div>
  );
}

export function AnalysisSettingsDialog({
  tableId,
  onClose,
  onSaved,
}: {
  /** null = create a new analysis */
  tableId: string | null;
  onClose: () => void;
  /** run = also classify now (all rows when an existing analysis changed) */
  onSaved: (tableId: string, run: boolean, isNew: boolean) => void;
}) {
  const [tables, setTables] = useState<DocTableSummary[]>([]);
  const [draft, setDraft] = useState<AnalysisDraft | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([api.listDocTables(), api.analysisDraft(tableId)])
      .then(([t, d]) => {
        setTables(t);
        setDraft(d);
      })
      .catch((e) => setErr(errMsg(e)));
  }, [tableId]);

  const sources = useMemo(() => tables.filter((t) => t.kind !== "analysis"), [tables]);
  const def = draft?.def;
  const source = sources.find((t) => t.id === def?.source_table);
  const taxTable = tables.find((t) => t.id === def?.taxonomy?.table);
  const sourceCols = source?.columns.map((c) => c.name) ?? [];
  const taxCols = taxTable?.columns.map((c) => c.name) ?? [];

  const setDef = (patch: Partial<AnalysisDefJson>) => setDraft((d) => (d ? { ...d, def: { ...d.def, ...patch } } : d));

  const changeSource = async (id: string) => {
    if (!draft) return;
    if (draft.tableId) {
      // editing: keep the rest, clear columns of the old source
      setDef({ source_table: id, text_columns: [], carry_columns: [] });
      return;
    }
    try {
      const fresh = await api.analysisDraft(null, id);
      setDraft({ ...fresh, name: draft.name || fresh.name, instruction: draft.instruction });
    } catch (e) {
      setErr(errMsg(e));
    }
  };

  const changeTaxonomy = (id: string) => {
    const t = tables.find((x) => x.id === id);
    if (!t) {
      setDef({ taxonomy: null, output_columns: ["หมวด", CONF] });
      return;
    }
    const cols = t.columns.map((c) => c.name);
    setDef({
      taxonomy: { table: t.id, levels: cols.slice(0, Math.min(cols.length, 4)), description: null, examples: null },
      output_columns: [...cols, CONF],
    });
  };

  const outputsNoConf = (def?.output_columns ?? []).filter((c) => c !== CONF);
  const withConf = (def?.output_columns ?? []).includes(CONF);
  const setOutputs = (cols: string[], conf = withConf) => setDef({ output_columns: conf ? [...cols, CONF] : cols });

  const extras = def?.extra_ai_columns ?? [];
  const setExtra = (i: number, patch: Partial<{ name: string; instruction: string }>) =>
    setDef({ extra_ai_columns: extras.map((e, j) => (j === i ? { ...e, ...patch } : e)) });

  const problem = (() => {
    if (!def) return null;
    if (!def.source_table) return th.anNeedSource;
    if (def.text_columns.length === 0) return th.anNeedText;
    if (def.taxonomy && def.taxonomy.levels.length === 0) return th.anNeedLevels;
    if (outputsNoConf.length === 0 && extras.length === 0) return th.anNeedOutputs;
    if (extras.some((e) => !e.name.trim())) return th.anNeedExtraName;
    return null;
  })();

  const save = async (run: boolean) => {
    if (!draft || problem) return;
    setBusy(true);
    setErr(null);
    try {
      const clean: AnalysisDefJson = {
        ...draft.def,
        extra_ai_columns: extras.map((e) => ({ name: e.name.trim(), instruction: e.instruction.trim() })),
      };
      const id = await api.saveAnalysis({ tableId: draft.tableId, name: draft.name, def: clean, instruction: draft.instruction });
      onSaved(id, run, !draft.tableId);
      onClose();
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal title={draft?.tableId ? th.anTitleEdit : th.anTitleNew} subtitle={th.anSubtitle} onClose={onClose} width={860}>
      {!draft || !def ? (
        <p className="muted">{err ?? th.loading}</p>
      ) : (
        <div className="an-form">
          <div className="an-row2">
            <label className="field">
              <span className="field-label">{th.anName}</span>
              <input className="input" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
            </label>
            <label className="field">
              <span className="field-label">{th.anSource}</span>
              <select className="select" value={def.source_table} onChange={(e) => void changeSource(e.target.value)}>
                {sources.map((t) => (
                  <option key={t.id} value={t.id}>{t.name} ({t.rowCount.toLocaleString("th-TH")} แถว)</option>
                ))}
              </select>
            </label>
          </div>

          <section className="an-section">
            <h3>{th.anTextCols}</h3>
            <p className="muted an-help">{th.anTextHelp}</p>
            <ColumnPicks columns={sourceCols} picked={def.text_columns} onChange={(v) => setDef({ text_columns: v })} searchable />
          </section>

          <section className="an-section">
            <h3>{th.anTaxonomy}</h3>
            <select className="select an-tax-select" value={def.taxonomy?.table ?? ""} onChange={(e) => changeTaxonomy(e.target.value)}>
              <option value="">{th.anNoTaxonomy}</option>
              {sources.filter((t) => t.id !== def.source_table).map((t) => (
                <option key={t.id} value={t.id}>{t.name} ({t.rowCount.toLocaleString("th-TH")} แถว)</option>
              ))}
            </select>
            {def.taxonomy && taxTable && (
              <>
                <p className="muted an-help">{th.anLevelsHelp}</p>
                <ColumnPicks
                  columns={taxCols}
                  picked={def.taxonomy.levels}
                  onChange={(v) => setDef({ taxonomy: { ...def.taxonomy!, levels: v } })}
                />
                <label className="field an-inline">
                  <span className="field-label">{th.anDescription}</span>
                  <select
                    className="input"
                    value={def.taxonomy.description ?? ""}
                    onChange={(e) => setDef({ taxonomy: { ...def.taxonomy!, description: e.target.value || null } })}
                  >
                    <option value="">—</option>
                    {taxCols.map((c) => <option key={c} value={c}>{c}</option>)}
                  </select>
                </label>
                <p className="muted an-help">{th.anOutputsHelp}</p>
                <ColumnPicks columns={taxCols} picked={outputsNoConf.filter((c) => taxCols.includes(c))} onChange={(v) => setOutputs(v)} />
              </>
            )}
            {!def.taxonomy && (
              <label className="field">
                <span className="field-label">{th.anFreeOutputs}</span>
                <input
                  className="input"
                  value={outputsNoConf.join(", ")}
                  onChange={(e) => setOutputs(e.target.value.split(",").map((s) => s.trim()).filter(Boolean))}
                />
              </label>
            )}
            <label className="check-row an-inline">
              <input type="checkbox" checked={withConf} onChange={(e) => setOutputs(outputsNoConf, e.target.checked)} />
              <span>{th.anConfidenceCol}</span>
            </label>
          </section>

          <section className="an-section">
            <h3>{th.anExtra}</h3>
            <p className="muted an-help">{th.anExtraHelp}</p>
            {extras.map((e, i) => (
              <div key={i} className="an-extra">
                <input className="input" value={e.name} placeholder={th.anExtraNamePh} aria-label={th.anExtraName} onChange={(ev) => setExtra(i, { name: ev.target.value })} />
                <MentionInput
                  value={e.instruction}
                  columns={sourceCols}
                  placeholder={th.anExtraInstrPh}
                  ariaLabel={th.anExtraInstr}
                  onChange={(v) => setExtra(i, { instruction: v })}
                />
                <button type="button" className="icon-btn" aria-label={th.anExtraRemove} onClick={() => setDef({ extra_ai_columns: extras.filter((_, j) => j !== i) })}>
                  <Trash2 size={16} strokeWidth={1.8} />
                </button>
              </div>
            ))}
            <button type="button" className="btn" onClick={() => setDef({ extra_ai_columns: [...extras, { name: "", instruction: "" }] })}>
              <Plus size={16} strokeWidth={1.8} /> {th.anExtraAdd}
            </button>
          </section>

          <section className="an-section">
            <h3>{th.anCarry}</h3>
            <p className="muted an-help">{th.anCarryHelp}</p>
            <ColumnPicks columns={sourceCols} picked={def.carry_columns} onChange={(v) => setDef({ carry_columns: v })} searchable />
          </section>

          <label className="field">
            <span className="field-label">{th.anInstruction}</span>
            <textarea className="textarea" rows={3} value={draft.instruction} placeholder={th.anInstructionPh} onChange={(e) => setDraft({ ...draft, instruction: e.target.value })} />
          </label>

          {(err || problem) && <div className={`banner ${err ? "err" : "warn"}`}>{err ?? problem}</div>}
          <div className="modal-actions">
            <button type="button" className="btn btn-lg" onClick={onClose} disabled={busy}>{th.cancel}</button>
            <button type="button" className="btn btn-lg" onClick={() => void save(false)} disabled={busy || !!problem}>{th.anSave}</button>
            <button type="button" className="btn btn-lg btn-primary" onClick={() => void save(true)} disabled={busy || !!problem}>
              {draft.tableId ? th.anSaveRerun : th.anSaveRun}
            </button>
          </div>
        </div>
      )}
    </Modal>
  );
}
