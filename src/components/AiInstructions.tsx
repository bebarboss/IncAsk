// ตั้งค่าโปรเจกต์ › คำสั่งถึง AI และต้นเหตุ: a free-text box sent with the classification prompt
// (categories and ต้นเหตุ), plus optional extras — source columns sent to help judge ต้นเหตุ, rules on
// columns that decide ต้นเหตุ without the AI, and whether a category's fixed ต้นเหตุ comes first.
import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { api, errMsg } from "../lib/api";
import type { CauseConfig, CauseRule, Project } from "../lib/types";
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
  const [preview, setPreview] = useState<{ changed: number; byRule: number[]; skippedHuman: number } | null>(null);

  useEffect(() => {
    api.getCauseConfig(project.id).then((c) => { setCfg(c); setSaved(c); }).catch((e) => setError(errMsg(e)));
    api.sourceColumns(project.id).then(setCols).catch(() => {});
  }, [project.id]);
  if (!cfg) return error ? <div className="err-box">{error}</div> : <SkeletonList rows={3} h={60} />;

  const dirty = JSON.stringify(cfg) !== JSON.stringify(saved);
  const set = (p: Partial<CauseConfig>) => { setCfg({ ...cfg, ...p }); setPreview(null); };
  const setRule = (i: number, p: Partial<CauseRule>) => set({ rules: cfg.rules.map((r, j) => (j === i ? { ...r, ...p } : r)) });

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const c = await api.saveCauseConfig(project.id, cfg);
      setCfg(c);
      setSaved(c);
      app.toast("✓ บันทึกแล้ว · มีผลกับการจัดหมวดครั้งถัดไป");
      if (c.rules.length) setPreview(await api.applyCauseRules(project.id, true));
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
      app.toast(`✓ ปรับต้นเหตุ ${fmtInt(r.changed)} ทิกเก็ต${r.skippedHuman ? ` · ข้าม ${fmtInt(r.skippedHuman)} ที่คนแก้แล้ว` : ""}`);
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
        {preview && saved?.rules.length ? (
          <div className="info-box" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
            <span>ทิกเก็ตที่จัดแล้ว: ถ้าใช้กฎนี้ ต้นเหตุจะเปลี่ยน {fmtInt(preview.changed)} ทิกเก็ต{preview.skippedHuman ? ` · ไม่แตะ ${fmtInt(preview.skippedHuman)} ทิกเก็ตที่คนแก้แล้ว` : ""}</span>
            <button className="btn" disabled={busy || dirty || preview.changed === 0} onClick={apply}>ใช้กับทิกเก็ตเดิมเลย (ไม่เรียก AI)</button>
          </div>
        ) : null}
      </section>

      {error && <div className="err-box" role="alert">{error}</div>}
      <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", position: "sticky", bottom: 0, padding: "8px 0", background: "var(--bg)" }}>
        <button className="btn" disabled={!dirty || busy} onClick={() => { setCfg(saved); setPreview(null); }}>ยกเลิกการแก้</button>
        <button className="btn btn-primary" disabled={!dirty || busy} onClick={save}>{busy ? "กำลังบันทึก…" : "บันทึก"}</button>
      </div>
    </div>
  );
}
