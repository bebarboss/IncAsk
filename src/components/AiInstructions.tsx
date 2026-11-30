// ตั้งค่าโปรเจกต์ › คำสั่งถึง AI และต้นเหตุ: a free-text box sent with the classification prompt
// (categories and ต้นเหตุ), plus optional extras — source columns sent to help judge ต้นเหตุ, rules on
// columns that decide ต้นเหตุ without the AI, and whether a category's fixed ต้นเหตุ comes first.
import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { api, errMsg } from "../lib/api";
import type { CauseApplyResult, CauseConfig, CauseRule, ExtraField, FieldRule, Project } from "../lib/types";
import { CAUSE_LABEL, CAUSES } from "../lib/cause";
import { fmtInt } from "../lib/format";
import { useApp } from "../state";
import { SkeletonList } from "./ui";

const OP_LABEL: Record<CauseRule["op"], string> = { eq: "เท่ากับ", contains: "มีคำว่า", starts: "ขึ้นต้นด้วย", empty: "ว่าง" };

const EXAMPLE = `ตัวอย่าง:
- ถ้า Solution บอกให้ร้านทำรายการใหม่ ล้างแคช หรือรีสตาร์ทแล้วใช้ได้ ให้ cause = user
- ถ้าต้องเปิด Incident หรือรอทีมระบบแก้ ให้ cause = program
- ทิกเก็ตที่พูดถึงการเปลี่ยนเป็นร้าน SBP ให้จัดเข้าหมวด Login › สอบถามข้อมูล`;

export function AiInstructions({ project }: { project: Project }) {
  const app = useApp();
  const [cfg, setCfg] = useState<CauseConfig | null>(null);
  const [saved, setSaved] = useState<CauseConfig | null>(null);
  const [cols, setCols] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [preview, setPreview] = useState<CauseApplyResult | null>(null);

  useEffect(() => {
    api.getCauseConfig(project.id).then((c) => { setCfg(c); setSaved(c); }).catch((e) => setError(errMsg(e)));
    api.sourceColumns(project.id).then(setCols).catch(() => {});
  }, [project.id]);
  if (!cfg) return error ? <div className="err-box">{error}</div> : <SkeletonList rows={3} h={60} />;

  const dirty = JSON.stringify(cfg) !== JSON.stringify(saved);
  const set = (p: Partial<CauseConfig>) => { setCfg({ ...cfg, ...p }); setPreview(null); };
  const setRule = (i: number, p: Partial<CauseRule>) => set({ rules: cfg.rules.map((r, j) => (j === i ? { ...r, ...p } : r)) });
  const setField = (i: number, p: Partial<ExtraField>) => set({ fields: cfg.fields.map((f, j) => (j === i ? { ...f, ...p } : f)) });
  const guessCol = cols.find((c) => /solution/i.test(c)) ?? cols.find((c) => /closure|group/i.test(c)) ?? "";

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const c = await api.saveCauseConfig(project.id, cfg);
      setCfg(c);
      setSaved(c);
      app.toast("✓ บันทึกแล้ว · มีผลกับการจัดหมวดครั้งถัดไป");
      if (c.rules.length || c.fields.length) setPreview(await api.applyCauseRules(project.id, true));
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    setBusy(true);
    try {
      const r = await api.applyCauseRules(project.id, false);
      app.toast(`✓ ปรับต้นเหตุ ${fmtInt(r.changed)} · คอลัมน์เพิ่มเติม ${fmtInt(r.extraChanged)} ทิกเก็ต${r.skippedHuman ? ` · ข้ามต้นเหตุ ${fmtInt(r.skippedHuman)} ที่คนแก้แล้ว` : ""}`);
      setPreview(await api.applyCauseRules(project.id, true));
    } catch (e) {
      app.toast(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <section className="card card-pad" aria-labelledby="ai-h">
        <h2 id="ai-h">คำสั่งเพิ่มเติมถึง AI ตอนจัดหมวด</h2>
        <p className="muted" style={{ fontSize: 13, lineHeight: 1.7 }}>
          พิมพ์สิ่งที่อยากให้ AI รู้หรือทำเพิ่ม — เกณฑ์ว่าแบบไหนเป็นปัญหาผู้ใช้หรือโปรแกรม, หมวดที่มักสับสน, คำเฉพาะของทีม · ส่งไปพร้อม prompt ทุกครั้งที่จัดหมวด
          ถ้าขัดกับคำสั่งพื้นฐาน AI จะทำตามข้อความนี้ (แต่ยังเลือกได้เฉพาะหมวดในตาราง)
        </p>
        <textarea className="input" rows={7} aria-label="คำสั่งเพิ่มเติมถึง AI" placeholder={EXAMPLE} value={cfg.instructions}
          onChange={(e) => set({ instructions: e.target.value })} style={{ resize: "vertical", lineHeight: 1.7, fontSize: 14 }} />
        <span className="field-hint">{cfg.instructions.length}/3000 ตัวอักษร · ทิกเก็ตที่จัดไปแล้วไม่เปลี่ยนเอง — กด "จัดใหม่…" ในหน้าผลลัพธ์ถ้าอยากให้ AI จัดตามคำสั่งใหม่</span>
        <div className="info-box" style={{ fontSize: 13 }}>
          กล่องนี้ใช้กับการเลือกหมวดและต้นเหตุเท่านั้น — อยากได้คอลัมน์ใหม่ในผลลัพธ์ (เช่น verify) ให้เพิ่มที่ "คอลัมน์เพิ่มเติมในผลลัพธ์" ด้านล่าง
        </div>
      </section>

      <section className="card card-pad" aria-labelledby="xf-h">
        <h2 id="xf-h">คอลัมน์เพิ่มเติมในผลลัพธ์</h2>
        <p className="muted" style={{ fontSize: 13, lineHeight: 1.7 }}>
          เพิ่มคอลัมน์ของทีมเอง เช่น verify · ค่าในคอลัมน์มาจากกฎตามคอลัมน์ในไฟล์ (ตรวจจากบนลงล่าง ไม่ใช้ AI) ถ้าไม่ตรงกฎใดจะใช้ค่าตั้งต้น หรือให้ AI ตัดสินตามคำสั่ง ·
          ใส่หลายคำในช่องค่าได้ด้วย | เช่น <span className="mono">incident|inc</span> · คอลัมน์จะแสดงในหน้าผลลัพธ์ สรุปผล และไฟล์ CSV · แก้ค่ารายทิกเก็ตได้ในแผงด้านข้าง
        </p>
        {cfg.fields.map((f, i) => (
          <FieldCard key={i} index={i} field={f} cols={cols} hits={preview?.byField?.[i]}
            onChange={(p) => setField(i, p)} onRemove={() => set({ fields: cfg.fields.filter((_, j) => j !== i) })} />
        ))}
        <div>
          <button className="btn" disabled={cfg.fields.length >= 10}
            onClick={() => set({ fields: [...cfg.fields, { name: "", rules: [{ col: guessCol, op: "contains", value: "", output: "" }], ai: false, instruction: "", default: "" }] })}>
            <Plus size={15} strokeWidth={2} aria-hidden="true" />เพิ่มคอลัมน์
          </button>
        </div>
      </section>

      <section className="card card-pad" aria-labelledby="ctx-h">
        <h2 id="ctx-h">คอลัมน์ประกอบที่ส่งให้ AI</h2>
        <p className="muted" style={{ fontSize: 13, lineHeight: 1.7 }}>
          ปกติ AI เห็นเฉพาะคอลัมน์ "ปัญหา" · เลือกคอลัมน์จากไฟล์ต้นทางเพิ่มได้ เช่น Solution, ClosureCode เพื่อช่วยตัดสินต้นเหตุ
          <b> คอลัมน์ที่เลือกจะถูกส่งไปยัง Gateway ด้วย</b> — อย่าเลือกคอลัมน์ที่มีข้อมูลส่วนตัว
        </p>
        {cols.length === 0 ? <span className="muted" style={{ fontSize: 13 }}>ยังไม่มีไฟล์ที่นำเข้า</span> : (
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(200px, 1fr))", gap: "2px 12px", maxHeight: 220, overflowY: "auto" }}>
            {cols.map((c) => (
              <label key={c} className="check" style={{ minHeight: 30 }}>
                <input type="checkbox" checked={cfg.contextCols.includes(c)} onChange={(e) => set({ contextCols: e.target.checked ? [...cfg.contextCols, c] : cfg.contextCols.filter((x) => x !== c) })} />
                <span className="ellipsis" title={c}>{c}</span>
              </label>
            ))}
          </div>
        )}
      </section>

      <section className="card card-pad" aria-labelledby="rules-h">
        <h2 id="rules-h">กฎต้นเหตุตามเงื่อนไข (ไม่ใช้ AI)</h2>
        <p className="muted" style={{ fontSize: 13, lineHeight: 1.7 }}>ตรวจจากบนลงล่าง กฎแรกที่ตรงจะใช้ก่อนทุกอย่าง · ไม่สนตัวพิมพ์เล็ก/ใหญ่ · ทิกเก็ตที่ไม่ตรงกฎใดใช้ต้นเหตุประจำหมวดหรือ AI</p>
        {cfg.rules.length > 0 && (
          <div className="table-wrap" style={{ border: "1px solid var(--border-soft)", borderRadius: 8 }}>
            <table className="tbl">
              <thead><tr><th style={{ width: 36 }}>#</th><th>คอลัมน์</th><th style={{ width: 130 }}>เงื่อนไข</th><th>ค่า</th><th style={{ width: 130 }}>ต้นเหตุ</th>{preview && <th style={{ width: 90 }} className="r">ตรง</th>}<th style={{ width: 44 }}><span className="sr-only">ลบ</span></th></tr></thead>
              <tbody>
                {cfg.rules.map((r, i) => (
                  <tr key={i}>
                    <td className="muted">{i + 1}</td>
                    <td style={{ padding: 4 }}>
                      <select className="select sm" aria-label={`กฎ ${i + 1} คอลัมน์`} value={r.col} onChange={(e) => setRule(i, { col: e.target.value })}>
                        <option value="">เลือกคอลัมน์</option>
                        {[...new Set([...cols, r.col].filter(Boolean))].map((c) => <option key={c} value={c}>{c}</option>)}
                      </select>
                    </td>
                    <td style={{ padding: 4 }}>
                      <select className="select sm" aria-label={`กฎ ${i + 1} เงื่อนไข`} value={r.op} onChange={(e) => setRule(i, { op: e.target.value as CauseRule["op"] })}>
                        {(Object.keys(OP_LABEL) as CauseRule["op"][]).map((o) => <option key={o} value={o}>{OP_LABEL[o]}</option>)}
                      </select>
                    </td>
                    <td style={{ padding: 4 }}>
                      {r.op !== "empty" && <input className="input" style={{ minHeight: 32, padding: "2px 8px", fontSize: 13 }} aria-label={`กฎ ${i + 1} ค่า`} value={r.value} placeholder="เช่น USER" onChange={(e) => setRule(i, { value: e.target.value })} />}
                    </td>
                    <td style={{ padding: 4 }}>
                      <select className="select sm" aria-label={`กฎ ${i + 1} ต้นเหตุ`} value={r.cause} onChange={(e) => setRule(i, { cause: e.target.value })}>
                        {CAUSES.map((c) => <option key={c} value={c}>{CAUSE_LABEL[c]}</option>)}
                      </select>
                    </td>
                    {preview && <td className="r num">{fmtInt(preview.byRule[i] ?? 0)}</td>}
                    <td><button className="icon-btn" aria-label={`ลบกฎ ${i + 1}`} onClick={() => set({ rules: cfg.rules.filter((_, j) => j !== i) })}><Trash2 size={15} strokeWidth={1.8} /></button></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
          <button className="btn" onClick={() => set({ rules: [...cfg.rules, { col: cols.find((c) => /closure|group/i.test(c)) ?? "", op: "eq", value: "", cause: "user" }] })}>
            <Plus size={15} strokeWidth={2} aria-hidden="true" />เพิ่มกฎ
          </button>
          <label className="check" style={{ marginLeft: "auto" }}>
            <input type="checkbox" checked={cfg.categoryFirst} onChange={(e) => set({ categoryFirst: e.target.checked })} />
            ใช้ต้นเหตุประจำหมวดก่อนคำตอบของ AI
          </label>
        </div>
      </section>

      {preview && (saved?.rules.length || saved?.fields.length) ? (
        <div className="info-box" role="status" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
          <span style={{ lineHeight: 1.7 }}>
            ทิกเก็ตที่จัดแล้ว: ถ้าใช้กฎที่บันทึกไว้ ต้นเหตุจะเปลี่ยน {fmtInt(preview.changed)} · คอลัมน์เพิ่มเติมจะเปลี่ยน {fmtInt(preview.extraChanged)} ทิกเก็ต
            {preview.skippedHuman ? ` · ไม่แตะต้นเหตุ ${fmtInt(preview.skippedHuman)} ทิกเก็ตที่คนแก้แล้ว` : ""}
            {saved?.fields.some((f) => f.ai) && <><br />คอลัมน์ที่ให้ AI ตัดสิน: ทิกเก็ตเดิมจะได้ค่าตั้งต้นไปก่อน — กด "จัดใหม่…" ในหน้าผลลัพธ์เพื่อให้ AI ตอบ</>}
          </span>
          <button className="btn" disabled={busy || dirty || (preview.changed === 0 && preview.extraChanged === 0)} onClick={apply}>ใช้กับทิกเก็ตเดิมเลย (ไม่เรียก AI)</button>
        </div>
      ) : null}

      {error && <div className="err-box" role="alert">{error}</div>}
      <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", position: "sticky", bottom: 0, padding: "8px 0", background: "var(--bg)" }}>
        <button className="btn" disabled={!dirty || busy} onClick={() => { setCfg(saved); setPreview(null); }}>ยกเลิกการแก้</button>
        <button className="btn btn-primary" disabled={!dirty || busy} onClick={save}>{busy ? "กำลังบันทึก…" : "บันทึก"}</button>
      </div>
    </div>
  );
}

function FieldCard({ index, field: f, cols, hits, onChange, onRemove }: {
  index: number; field: ExtraField; cols: string[]; hits?: number;
  onChange: (p: Partial<ExtraField>) => void; onRemove: () => void;
}) {
  const n = index + 1;
  const setRule = (i: number, p: Partial<FieldRule>) => onChange({ rules: f.rules.map((r, j) => (j === i ? { ...r, ...p } : r)) });
  const small = { minHeight: 32, padding: "2px 8px", fontSize: 13 };
  return (
    <div style={{ border: "1px solid var(--border-soft)", borderRadius: 10, padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
      <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
        <label htmlFor={`xf-${n}`} style={{ fontWeight: 600, fontSize: 13, whiteSpace: "nowrap" }}>ชื่อคอลัมน์</label>
        <input id={`xf-${n}`} className="input" style={{ ...small, maxWidth: 260 }} value={f.name} placeholder="เช่น verify" onChange={(e) => onChange({ name: e.target.value })} />
        {hits != null && <span className="muted" style={{ fontSize: 12 }}>ตรงกฎ {fmtInt(hits)} ทิกเก็ต</span>}
        <button className="icon-btn" style={{ marginLeft: "auto" }} aria-label={`ลบคอลัมน์ ${f.name || n}`} onClick={onRemove}><Trash2 size={15} strokeWidth={1.8} /></button>
      </div>
      {f.rules.length > 0 && (
        <div className="table-wrap" style={{ border: "1px solid var(--border-soft)", borderRadius: 8 }}>
          <table className="tbl">
            <thead><tr><th style={{ width: 30 }}>#</th><th>ถ้าคอลัมน์</th><th style={{ width: 120 }}>เงื่อนไข</th><th>ค่า</th><th>ใส่ค่า</th><th style={{ width: 44 }}><span className="sr-only">ลบ</span></th></tr></thead>
            <tbody>
              {f.rules.map((r, i) => (
                <tr key={i}>
                  <td className="muted">{i + 1}</td>
                  <td style={{ padding: 4 }}>
                    <select className="select sm" aria-label={`คอลัมน์ ${n} กฎ ${i + 1} คอลัมน์`} value={r.col} onChange={(e) => setRule(i, { col: e.target.value })}>
                      <option value="">เลือกคอลัมน์</option>
                      {[...new Set([...cols, r.col].filter(Boolean))].map((c) => <option key={c} value={c}>{c}</option>)}
                    </select>
                  </td>
                  <td style={{ padding: 4 }}>
                    <select className="select sm" aria-label={`คอลัมน์ ${n} กฎ ${i + 1} เงื่อนไข`} value={r.op} onChange={(e) => setRule(i, { op: e.target.value as FieldRule["op"] })}>
                      {(Object.keys(OP_LABEL) as CauseRule["op"][]).map((o) => <option key={o} value={o}>{OP_LABEL[o]}</option>)}
                    </select>
                  </td>
                  <td style={{ padding: 4 }}>
                    {r.op !== "empty" && <input className="input" style={small} aria-label={`คอลัมน์ ${n} กฎ ${i + 1} ค่า`} value={r.value} placeholder="เช่น incident|inc" onChange={(e) => setRule(i, { value: e.target.value })} />}
                  </td>
                  <td style={{ padding: 4 }}>
                    <input className="input" style={small} aria-label={`คอลัมน์ ${n} กฎ ${i + 1} ใส่ค่า`} value={r.output} placeholder="เช่น รอตรวจสอบ" onChange={(e) => setRule(i, { output: e.target.value })} />
                  </td>
                  <td><button className="icon-btn" aria-label={`ลบกฎ ${i + 1} ของคอลัมน์ ${n}`} onClick={() => onChange({ rules: f.rules.filter((_, j) => j !== i) })}><Trash2 size={15} strokeWidth={1.8} /></button></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <div>
        <button className="btn btn-ghost" onClick={() => onChange({ rules: [...f.rules, { col: f.rules[f.rules.length - 1]?.col ?? "", op: "contains", value: "", output: "" }] })}>
          <Plus size={15} strokeWidth={2} aria-hidden="true" />เพิ่มกฎ
        </button>
      </div>
      <fieldset style={{ border: 0, padding: 0, margin: 0, display: "flex", flexDirection: "column", gap: 8 }}>
        <legend style={{ fontWeight: 600, fontSize: 13, marginBottom: 6 }}>{f.rules.length ? "ถ้าไม่ตรงกฎใด" : "ค่าของคอลัมน์"}</legend>
        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          <label className="check"><input type="radio" name={`xf-mode-${n}`} checked={!f.ai} onChange={() => onChange({ ai: false })} />ใส่ค่า</label>
          <input className="input" style={{ ...small, maxWidth: 220 }} aria-label={`คอลัมน์ ${n} ค่าตั้งต้น`} value={f.default} placeholder={f.ai ? "ค่าเมื่อ AI ไม่ตอบ (ไม่บังคับ)" : "เช่น User"}
            onChange={(e) => onChange({ default: e.target.value })} />
          <label className="check" style={{ marginLeft: 12 }}><input type="radio" name={`xf-mode-${n}`} checked={f.ai} onChange={() => onChange({ ai: true })} />ให้ AI ตัดสิน</label>
        </div>
        {f.ai && (
          <>
            <textarea className="input" rows={3} aria-label={`คอลัมน์ ${n} คำสั่งถึง AI`} value={f.instruction} onChange={(e) => onChange({ instruction: e.target.value })}
              placeholder={'เช่น ถ้า Solution พูดถึงการเปิดหรืออ้าง incident / INC ให้ตอบ "รอตรวจสอบ" ไม่งั้นตอบ "User"'}
              style={{ resize: "vertical", lineHeight: 1.7, fontSize: 14 }} />
            <span className="field-hint">AI เห็นข้อความปัญหาและ "คอลัมน์ประกอบที่ส่งให้ AI" ด้านล่าง — ถ้าคำสั่งอ้างถึงคอลัมน์ไหน (เช่น Solution) ต้องติ๊กคอลัมน์นั้นด้วย</span>
          </>
        )}
      </fieldset>
    </div>
  );
}
