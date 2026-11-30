// ตั้งค่าโปรเจกต์ › คำสั่งถึง AI: one free-text box sent with the classification prompt. It can also
// ask for extra result columns ("เพิ่ม column ชื่อ verify …"): the AI fills them per ticket. Source
// columns the text names (e.g. Solution) are sent with each ticket.
import { useEffect, useMemo, useState } from "react";
import { api, errMsg } from "../lib/api";
import type { CauseConfig, Project } from "../lib/types";
import { useApp } from "../state";
import { SkeletonList } from "./ui";

const EXAMPLE = `ตัวอย่าง:
- ตรวจสอบ column Solution ถ้ามีการเปิดหรืออ้างอิง Incident หรือ INC เพิ่ม column ชื่อ verify ใส่ "รอตรวจสอบ" ถ้าไม่ใช่ใส่ "User"
- ทิกเก็ตที่พูดถึงการเปลี่ยนเป็นร้าน SBP ให้จัดเข้าหมวด Login › สอบถามข้อมูล`;

export function AiInstructions({ project }: { project: Project }) {
  const app = useApp();
  const [cfg, setCfg] = useState<CauseConfig | null>(null);
  const [text, setText] = useState("");
  const [cols, setCols] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.getCauseConfig(project.id).then((c) => { setCfg(c); setText(c.instructions); }).catch((e) => setError(errMsg(e)));
    api.sourceColumns(project.id).then(setCols).catch(() => {});
  }, [project.id]);
  // the same match as the backend: names of 3+ characters found in the text, ignoring case
  const named = useMemo(() => {
    const t = text.toLowerCase();
    return cols.filter((c) => c.trim().length >= 3 && t.includes(c.trim().toLowerCase()));
  }, [text, cols]);
  if (!cfg) return error ? <div className="err-box">{error}</div> : <SkeletonList rows={1} h={160} />;

  const dirty = text !== cfg.instructions;
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      // only the box is left: older rules, extra-column settings and ticked columns are dropped
      const c = await api.saveCauseConfig(project.id, { ...cfg, instructions: text, rules: [], fields: [], contextCols: [] });
      setCfg(c);
      setText(c.instructions);
      app.toast("✓ บันทึกแล้ว · มีผลกับการจัดหมวดครั้งถัดไป");
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <section className="card card-pad" aria-labelledby="ai-h">
        <h2 id="ai-h">คำสั่งเพิ่มเติมถึง AI ตอนจัดหมวด</h2>
        <p className="muted" style={{ fontSize: 13, lineHeight: 1.7 }}>
          พิมพ์สิ่งที่อยากให้ AI รู้หรือทำเพิ่ม เช่น หมวดที่มักสับสน คำเฉพาะของทีม หรือขอคอลัมน์ใหม่ในผลลัพธ์ (บอกชื่อคอลัมน์และค่าที่ต้องใส่)
          · ส่งไปพร้อม prompt ทุกครั้งที่จัดหมวด
        </p>
        <textarea className="input" rows={8} aria-label="คำสั่งเพิ่มเติมถึง AI" placeholder={EXAMPLE} value={text}
          onChange={(e) => setText(e.target.value)} style={{ resize: "vertical", lineHeight: 1.7, fontSize: 14 }} />
        <span className="field-hint">{text.length}/3000 ตัวอักษร · ทิกเก็ตที่จัดไปแล้วไม่เปลี่ยนเอง — กด "จัดใหม่…" ในหน้าผลลัพธ์ถ้าอยากให้ AI จัดตามคำสั่งใหม่</span>
        {named.length > 0 && (
          <div className="info-box" style={{ fontSize: 13 }}>
            <span>คอลัมน์ที่คำสั่งพูดถึงจะถูกส่งไปยัง Gateway พร้อมทิกเก็ตด้วย: <b>{named.join(", ")}</b> — อย่าอ้างคอลัมน์ที่มีข้อมูลส่วนตัว</span>
          </div>
        )}
      </section>

      {error && <div className="err-box" role="alert">{error}</div>}
      <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", position: "sticky", bottom: 0, padding: "8px 0", background: "var(--bg)" }}>
        <button className="btn" disabled={!dirty || busy} onClick={() => setText(cfg.instructions)}>ยกเลิกการแก้</button>
        <button className="btn btn-primary" disabled={!dirty || busy} onClick={save}>{busy ? "กำลังบันทึก…" : "บันทึก"}</button>
      </div>
    </div>
  );
}
