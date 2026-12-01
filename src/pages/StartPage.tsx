// หน้าเริ่มต้น (SPEC_v2 §1, artboard 0): สร้างใหม่ / เปิด / เปิดล่าสุด / กู้คืน
import { useEffect, useMemo, useState } from "react";
import { FilePlus2, FolderOpen, Loader2, RotateCcw, Search, X } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, errMsg } from "../lib/api";
import type { RecentFile, RecoverableFile } from "../lib/types";
import { th } from "../i18n/th";
import { useApp } from "../state";
import { Logo } from "../components/ui";

function fmtWhen(ms: number): string {
  try {
    return new Date(ms).toLocaleString("th-TH", { dateStyle: "medium", timeStyle: "short" });
  } catch {
    return "—";
  }
}

function shortPath(path: string): string {
  const t = path.trim();
  if (t.length <= 42) return t;
  return `${t.slice(0, 18)}…${t.slice(-18)}`;
}

export default function StartPage() {
  const app = useApp();
  const [q, setQ] = useState("");
  const [recent, setRecent] = useState<RecentFile[]>([]);
  const [recoverable, setRecoverable] = useState<RecoverableFile[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const reloadLists = async () => {
    const [r, rec] = await Promise.all([api.listRecentFiles(), api.listRecoverable()]);
    setRecent(r);
    setRecoverable(rec);
  };

  useEffect(() => {
    reloadLists().catch((e) => setErr(errMsg(e)));
  }, []);

  const filtered = useMemo(() => {
    const needle = q.trim().toLowerCase();
    if (!needle) return recent;
    return recent.filter((f) => f.name.toLowerCase().includes(needle) || f.path.toLowerCase().includes(needle));
  }, [q, recent]);

  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    setErr(null);
    try {
      await fn();
      await reloadLists();
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const pickOpen = async () => {
    if (api.mock) {
      await app.openFile("C:\\Users\\demo\\Documents\\CallCenter_2569.incask");
      return;
    }
    const picked = await open({
      multiple: false,
      filters: [{ name: "IncAsk", extensions: ["incask"] }],
    });
    if (typeof picked === "string") await app.openFile(picked);
  };

  return (
    <div className={`start-page${busy ? " is-busy" : ""}`} aria-busy={busy}>
      <header className="start-top">
        <Logo />
      </header>

      <div className="start-body">
        <section className="start-main" aria-label="เริ่มงาน">
          {recoverable.length > 0 && (
            <div className="start-recover" role="status">
              <RotateCcw size={18} strokeWidth={1.8} aria-hidden="true" />
              <div className="start-recover-text">
                <strong>พบงานที่ยังไม่ได้บันทึกของ {recoverable[0].name}</strong>
                <span className="muted" title={recoverable[0].path || undefined}>
                  {recoverable[0].path ? `${shortPath(recoverable[0].path)} · ` : ""}
                  {fmtWhen(recoverable[0].modifiedAt)}
                </span>
              </div>
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={() => run(async () => { await app.recoverFile(recoverable[0].id); })}
              >
                กู้คืน
              </button>
              <button
                className="btn"
                disabled={busy}
                onClick={() => run(async () => { await api.discardRecovery(recoverable[0].id); })}
              >
                ละทิ้ง
              </button>
            </div>
          )}

          <h1 className="start-title">เริ่มงาน</h1>
          {busy && (
            <p className="start-busy muted" role="status">
              <Loader2 size={16} strokeWidth={1.8} className="spin" aria-hidden />
              กำลังเปิดไฟล์…
            </p>
          )}
          <div className="start-actions">
            <button className="start-card" disabled={busy} onClick={() => run(async () => { await app.newFile(); })}>
              <span className="start-card-icon primary" aria-hidden="true"><FilePlus2 size={22} strokeWidth={1.8} /></span>
              <span className="start-card-body">
                <span className="start-card-title">{th.fileNew}</span>
                <span className="muted">เริ่มจากโมเดลว่าง แล้วนำเข้าตาราง</span>
              </span>
              <kbd>Ctrl+N</kbd>
            </button>
            <button className="start-card" disabled={busy} onClick={() => run(pickOpen)}>
              <span className="start-card-icon soft" aria-hidden="true"><FolderOpen size={22} strokeWidth={1.8} /></span>
              <span className="start-card-body">
                <span className="start-card-title">{th.fileOpen}</span>
                <span className="muted">ไฟล์ .incask ในเครื่องหรือโฟลเดอร์แชร์</span>
              </span>
              <kbd>Ctrl+O</kbd>
            </button>
          </div>
          <p className="start-footnote muted">
            หนึ่งไฟล์ = หนึ่งงาน เก็บตาราง เส้นเชื่อม ตาราง Analysis และหน้ารายงานไว้ครบในไฟล์เดียว ส่งต่อให้ทีมได้ทันที
          </p>
          {err && <p className="msg-error" role="alert">{err}</p>}
        </section>

        <aside className="start-recent" aria-label="เปิดล่าสุด">
          <div className="start-recent-head">
            <h2>เปิดล่าสุด</h2>
            <label className="start-search">
              <Search size={16} strokeWidth={1.8} aria-hidden="true" />
              <input
                value={q}
                onChange={(e) => setQ(e.target.value)}
                placeholder="ค้นหา"
                aria-label="ค้นหาไฟล์ล่าสุด"
              />
              {q && (
                <button type="button" className="icon-btn" aria-label="ล้างคำค้น" onClick={() => setQ("")}>
                  <X size={14} strokeWidth={1.8} />
                </button>
              )}
            </label>
          </div>
          <ul className="start-recent-list">
            {filtered.length === 0 && <li className="muted" style={{ padding: "12px 4px" }}>ยังไม่มีไฟล์ล่าสุด</li>}
            {filtered.map((f) => (
              <li key={f.path}>
                <button
                  className="start-recent-item"
                  disabled={busy}
                  onClick={() => run(async () => { await app.openFile(f.path); })}
                >
                  <span className="inc-badge" aria-hidden="true">INC</span>
                  <span className="start-recent-meta">
                    <span className="start-recent-name">{f.name}</span>
                    <span className="muted mono" title={f.path}>{shortPath(f.path)}</span>
                    <span className="muted">{f.tableCount} ตาราง · {fmtWhen(f.modifiedAt)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </aside>
      </div>
    </div>
  );
}
