// แถบบน 44px (SPEC_v2 §3, คอมโพเนนต์ · แถบบน): โลโก้ · เมนูไฟล์ · ชื่อไฟล์+จุดสกปรก · undo/redo · usage
import { useEffect, useRef, useState } from "react";
import { ChevronDown, Redo2, Undo2 } from "lucide-react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { KeyUsageChip } from "./KeyUsageChip";
import { docUndo } from "./UndoStack";
import { th } from "../i18n/th";
import { useApp } from "../state";
import { api, errMsg } from "../lib/api";

export function AppTopBar() {
  const app = useApp();
  const { session, page } = app;
  const onStart = page.name === "start";
  const [menuOpen, setMenuOpen] = useState(false);
  const [recent, setRecent] = useState<{ path: string; name: string }[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [undoTick, setUndoTick] = useState(0);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => docUndo.subscribe(() => setUndoTick((n) => n + 1)), []);
  useEffect(() => { docUndo.clear(); }, [session?.path]);
  void undoTick;

  useEffect(() => {
    if (!menuOpen) return;
    api.listRecentFiles().then((r) => setRecent(r.map((x) => ({ path: x.path, name: x.name })))).catch(() => {});
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false);
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") setMenuOpen(false); };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [menuOpen]);

  useEffect(() => {
    const onOpen = () => { run(pickOpen); };
    const onSaveAs = () => { run(doSaveAs); };
    const onClose = () => { run(askClose); };
    window.addEventListener("incask:file-open", onOpen);
    window.addEventListener("incask:file-save-as", onSaveAs);
    window.addEventListener("incask:file-close", onClose);
    return () => {
      window.removeEventListener("incask:file-open", onOpen);
      window.removeEventListener("incask:file-save-as", onSaveAs);
      window.removeEventListener("incask:file-close", onClose);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session]);

  const run = async (fn: () => Promise<void>) => {
    setErr(null);
    try {
      await fn();
      setMenuOpen(false);
    } catch (e) {
      setErr(errMsg(e));
    }
  };

  const pickOpen = async () => {
    if (api.mock) {
      await app.openFile("C:\\Users\\demo\\Documents\\CallCenter_2569.incask");
      return;
    }
    const picked = await open({ multiple: false, filters: [{ name: "IncAsk", extensions: ["incask"] }] });
    if (typeof picked === "string") await app.openFile(picked);
  };

  const doSave = async () => {
    if (!session) return;
    if (!session.path) {
      await doSaveAs();
      return;
    }
    await app.saveFile();
  };

  const doSaveAs = async () => {
    if (api.mock) {
      await app.saveFileAs("C:\\Users\\demo\\Documents\\ไม่มีชื่อ.incask");
      return;
    }
    const picked = await save({
      filters: [{ name: "IncAsk", extensions: ["incask"] }],
      defaultPath: session?.name ?? "ไม่มีชื่อ.incask",
    });
    if (typeof picked === "string") await app.saveFileAs(picked);
  };

  const askClose = async () => {
    if (!session) return;
    if (session.dirty) {
      const choice = window.confirm("มีการแก้ไขที่ยังไม่ได้บันทึก\nตกลง = บันทึกแล้วปิด · ยกเลิก = อยู่ต่อ\n(ใช้กล่องยืนยันเต็มในขั้นถัดไป)");
      if (!choice) return;
      try {
        if (!session.path) await doSaveAs();
        else await app.saveFile();
      } catch (e) {
        setErr(errMsg(e));
        return;
      }
      await app.closeFile(false);
    } else {
      await app.closeFile(false);
    }
  };

  return (
    <header className="app-topbar" aria-label="แถบบน">
      <div className="topbar-left">
        {!onStart && <span className="logo-mark" aria-hidden="true">I</span>}
        <div className="file-menu" ref={menuRef}>
          <button
            className="file-menu-btn"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen((v) => !v)}
          >
            {th.fileMenu} <ChevronDown size={14} strokeWidth={1.8} aria-hidden="true" />
          </button>
          {menuOpen && (
            <div className="file-menu-pop" role="menu">
              <button role="menuitem" onClick={() => run(async () => { await app.newFile(); })}>{th.fileNew}<kbd>Ctrl+N</kbd></button>
              <button role="menuitem" onClick={() => run(pickOpen)}>{th.fileOpen}<kbd>Ctrl+O</kbd></button>
              <div className="menu-sub">
                <span className="muted">{th.fileRecent}</span>
                {recent.length === 0 && <span className="muted" style={{ padding: "6px 12px" }}>—</span>}
                {recent.slice(0, 8).map((r) => (
                  <button key={r.path} role="menuitem" onClick={() => run(async () => { await app.openFile(r.path); })}>{r.name}</button>
                ))}
              </div>
              <hr />
              <button role="menuitem" disabled={!session || session.readOnly} onClick={() => run(doSave)}>{th.fileSave}<kbd>Ctrl+S</kbd></button>
              <button role="menuitem" disabled={!session || session.readOnly} onClick={() => run(doSaveAs)}>{th.fileSaveAs}<kbd>Ctrl+Shift+S</kbd></button>
              <button role="menuitem" disabled={!session} onClick={() => run(askClose)}>{th.fileClose}<kbd>Ctrl+W</kbd></button>
              <hr />
              <button
                role="menuitem"
                onClick={() => run(async () => {
                  const src = api.mock
                    ? "C:\\Users\\demo\\AppData\\Roaming\\IncAsk\\projects\\p-demo.sqlite"
                    : await api.pickFile([{ name: "IncAsk v0.6", extensions: ["sqlite"] }]);
                  if (!src) return;
                  const dest = api.mock
                    ? "C:\\Users\\demo\\Documents\\นำเข้า_v06.incask"
                    : await api.pickSavePath("นำเข้า.incask", [{ name: "IncAsk", extensions: ["incask"] }]);
                  if (!dest) return;
                  const r = await api.importLegacyProject({ path: src, dest });
                  await app.openFile(r.path);
                  app.toast(`นำเข้าแล้ว · ทิกเก็ต ${r.importedRows} · หมวด ${r.referenceRows}`);
                })}
              >
                {th.fileImportLegacy}
              </button>
            </div>
          )}
        </div>
        {session && (
          <>
            <span className="topbar-sep" aria-hidden="true" />
            <span className="topbar-filename" title={session.path ?? undefined}>
              {session.name}
              {session.dirty && <span className="dirty-dot" title={th.unsaved} aria-label={th.unsaved} />}
              {session.dirty && <span className="dirty-label">{th.unsaved}</span>}
              {session.readOnly && session.lockedBy && (
                <span className="readonly-chip" title={`${session.lockedBy.user} @ ${session.lockedBy.machine}`}>
                  ดูอย่างเดียว · {session.lockedBy.user}
                </span>
              )}
            </span>
          </>
        )}
      </div>
      <div className="topbar-right">
        <button
          className="icon-btn"
          aria-label={th.undo}
          disabled={!session || !docUndo.canUndo}
          title={docUndo.canUndo ? `${th.undo}: ${docUndo.undoLabel}` : th.undo}
          onClick={() => { void docUndo.undo().catch((e) => setErr(errMsg(e))); }}
        >
          <Undo2 size={18} strokeWidth={1.8} />
        </button>
        <button
          className="icon-btn"
          aria-label={th.redo}
          disabled={!session || !docUndo.canRedo}
          title={docUndo.canRedo ? `${th.redo}: ${docUndo.redoLabel}` : th.redo}
          onClick={() => { void docUndo.redo().catch((e) => setErr(errMsg(e))); }}
        >
          <Redo2 size={18} strokeWidth={1.8} />
        </button>
        <KeyUsageChip />
      </div>
      {err && <div className="topbar-error" role="alert">{err}</div>}
    </header>
  );
}
