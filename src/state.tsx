import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errMsg } from "./lib/api";
import type { AppInfo, ClassifyProgress, FileSession, GatewayStatus, Project, Settings } from "./lib/types";

export type DocView = "report" | "data" | "model";
/** The report view (แสดงผล) is switched off for now: hidden in the rail, and asking for it opens Data. */
export const REPORT_ENABLED = false;
const usableView = (v: DocView): DocView => (v === "report" && !REPORT_ENABLED ? "data" : v);
export type AppSection = "gateway" | "usage" | "theme" | "backup" | "about";
/** @deprecated v0.6 tabs — kept so unused pages still typecheck until later steps remove them */
export type ProjectTab = "import" | "classify" | "results" | "summary" | "settings";

export type Page =
  | { name: "setup" }
  | { name: "start" }
  | { name: "document"; view: DocView }
  /** @deprecated */
  | { name: "project"; tab: ProjectTab }
  /** @deprecated — use settings dialog */
  | { name: "app"; section: AppSection };

interface Ctx {
  ready: boolean;
  loadError: string | null;
  info: AppInfo | null;
  settings: Settings;
  updateSettings: (patch: Partial<Settings>) => Promise<void>;
  refreshSettings: () => Promise<void>;
  gateway: GatewayStatus;
  recheckGateway: () => Promise<void>;
  page: Page;
  go: (p: Page) => void;
  session: FileSession | null;
  view: DocView;
  setView: (v: DocView) => void;
  settingsOpen: boolean;
  setSettingsOpen: (v: boolean) => void;
  settingsSection: AppSection;
  setSettingsSection: (s: AppSection) => void;
  newFile: () => Promise<void>;
  openFile: (path: string) => Promise<void>;
  saveFile: () => Promise<void>;
  saveFileAs: (path: string) => Promise<void>;
  closeFile: (save: boolean) => Promise<void>;
  recoverFile: (id: string) => Promise<void>;
  markDirty: () => Promise<void>;
  /** Refresh the open-file badge without changing the current view. */
  noteSession: (s: FileSession) => void;
  fullscreen: boolean;
  setFullscreen: (v: boolean) => void;
  /** legacy .incask zip path waiting (v0.6 open) — kept for double-click until step 10 */
  incaskPath: string | null;
  setIncaskPath: (p: string | null) => void;
  toast: (msg: string) => void;
  reload: () => Promise<void>;
  // ---- legacy v0.6 shims (unused by v2 shell; keep pages compiling) ----
  projects: Project[];
  refreshProjects: () => Promise<void>;
  activeProject: Project | null;
  setActiveProject: (id: string) => void;
  jobs: Record<string, ClassifyProgress>;
  exportOpen: boolean;
  setExportOpen: (v: boolean) => void;
}

const AppCtx = createContext<Ctx | null>(null);

export const DEFAULT_SETTINGS: Settings = {
  theme: "system",
  font: "looped",
  userName: "",
  setupDone: false,
  gatewayUrl: "",
  model: "godev1",
  concurrency: 8,
  batchSize: 10,
  updateUrl: "",
  autoCheckUpdate: true,
  sidebarCollapsed: false,
  lastProjectId: null,
  lastTestAt: null,
  lastTestOk: null,
  lastTestModel: null,
  chatModel: "godev1",
  recentFiles: [],
};

export function AppProvider({ children }: { children: ReactNode }) {
  const [ready, setReady] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [gateway, setGateway] = useState<GatewayStatus>({ state: "unknown", message: null, checkedAt: 0 });
  const [page, setPage] = useState<Page>({ name: "start" });
  const [session, setSession] = useState<FileSession | null>(null);
  const [view, setViewState] = useState<DocView>(usableView("report"));
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<AppSection>("gateway");
  const [fullscreen, setFs] = useState(false);
  const [incaskPath, setIncaskPath] = useState<string | null>(null);
  const [toastMsg, setToastMsg] = useState<string | null>(null);
  const [projects, setProjects] = useState<Project[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [jobs] = useState<Record<string, ClassifyProgress>>({});
  const [exportOpen, setExportOpen] = useState(false);
  const toastTimer = useRef<number>();
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const refreshProjects = useCallback(async () => {
    try {
      const ps = await api.listProjects();
      setProjects(ps);
      setActiveId((cur) => (cur && ps.some((p) => p.id === cur) ? cur : ps[0]?.id ?? null));
    } catch {
      /* legacy path optional in v2 */
    }
  }, []);
  const setActiveProject = useCallback((id: string) => setActiveId(id), []);
  const activeProject = projects.find((p) => p.id === activeId) ?? null;

  const setFullscreen = useCallback((v: boolean) => {
    setFs(v);
    if (!api.mock) import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().setFullscreen(v)).catch(() => {});
  }, []);

  const recheckGateway = useCallback(async () => {
    try {
      setGateway(await api.checkGateway());
    } catch (e) {
      setGateway({ state: "error", message: errMsg(e), checkedAt: Date.now() });
    }
  }, []);

  const applySession = useCallback((s: FileSession | null) => {
    setSession(s);
    if (s) setPage({ name: "document", view: usableView("report") });
    else setPage({ name: "start" });
  }, []);

  const noteSession = useCallback((s: FileSession) => {
    setSession(s);
  }, []);

  const reload = useCallback(async () => {
    setLoadError(null);
    try {
      const [s, i, cur] = await Promise.all([api.getSettings(), api.appInfo(), api.fileSession()]);
      setSettings({ ...DEFAULT_SETTINGS, ...s, recentFiles: s.recentFiles ?? [], chatModel: s.chatModel ?? s.model });
      setInfo(i);
      applySession(cur);
      if (!s.setupDone) setPage({ name: "setup" });
      else if (!cur) setPage(initialPage());
      else if (api.mock) {
        const init = initialPage();
        if (init.name === "document") setPage(init);
      }
      setReady(true);
      if (s.setupDone) recheckGateway();
      // pending open: treat as v2 file open when possible
      api.pendingOpenFile().then((p) => {
        if (!p) return;
        api.fileOpen(p).then(applySession).catch(() => setIncaskPath(p));
      }).catch(() => {});
    } catch (e) {
      setLoadError(errMsg(e));
    }
  }, [applySession, recheckGateway]);

  useEffect(() => { reload(); }, [reload]);

  useEffect(() => {
    document.documentElement.dataset.theme = settings.theme;
    document.documentElement.dataset.font = settings.font;
  }, [settings.theme, settings.font]);

  useEffect(() => {
    const offs = [
      api.on("gateway-status", (s) => setGateway(s)),
      api.on("open-incask", (p) => {
        api.fileOpen(p).then(applySession).catch(() => setIncaskPath(p));
      }),
    ];
    const t = window.setInterval(() => {
      if (settingsRef.current.setupDone) api.gatewayStatus().then(setGateway).catch(() => {});
    }, 30_000);
    const hb = window.setInterval(() => {
      if (session && !session.readOnly && session.path) api.fileLockHeartbeat().catch(() => {});
    }, 30_000);
    return () => {
      offs.forEach((p) => p.then((f) => f()));
      clearInterval(t);
      clearInterval(hb);
    };
  }, [applySession, session]);

  const updateSettings = useCallback(async (patch: Partial<Settings>) => {
    const next = { ...settingsRef.current, ...patch };
    setSettings(next);
    setSettings(await api.saveSettings(next));
  }, []);

  const refreshSettings = useCallback(async () => {
    setSettings(await api.getSettings());
  }, []);

  const toast = useCallback((msg: string) => {
    setToastMsg(msg);
    clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToastMsg(null), 2600);
  }, []);

  const newFile = useCallback(async () => {
    applySession(await api.fileNew());
    setViewState("model");
    setPage({ name: "document", view: "model" });
  }, [applySession]);

  const openFile = useCallback(async (path: string) => {
    applySession(await api.fileOpen(path));
    await refreshSettings();
  }, [applySession, refreshSettings]);

  const saveFile = useCallback(async () => {
    applySession(await api.fileSave());
    await refreshSettings();
    toast("บันทึกแล้ว");
  }, [applySession, refreshSettings, toast]);

  const saveFileAs = useCallback(async (path: string) => {
    applySession(await api.fileSaveAs(path));
    await refreshSettings();
    toast("บันทึกแล้ว");
  }, [applySession, refreshSettings, toast]);

  const closeFile = useCallback(async (save: boolean) => {
    await api.fileClose(save);
    applySession(null);
  }, [applySession]);

  const recoverFile = useCallback(async (id: string) => {
    applySession(await api.recoverFile(id));
  }, [applySession]);

  const markDirty = useCallback(async () => {
    applySession(await api.fileMarkDirty());
  }, [applySession]);

  const setView = useCallback((want: DocView) => {
    const v = usableView(want);
    setViewState(v);
    setPage({ name: "document", view: v });
  }, []);

  const go = useCallback((p: Page) => {
    if (p.name === "app") {
      setSettingsSection(p.section);
      setSettingsOpen(true);
      return;
    }
    if (p.name === "project") {
      // v0.6 pages are hidden in the shell; send user to start
      setPage({ name: "start" });
      return;
    }
    if (p.name === "document") {
      const v = usableView(p.view);
      setPage({ ...p, view: v });
      setViewState(v);
      return;
    }
    setPage(p);
  }, []);

  // keyboard: Ctrl+N/O/S/Shift+S/W
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      if (page.name === "setup") return;
      const k = e.key.toLowerCase();
      if (k === "n") {
        e.preventDefault();
        newFile().catch(() => {});
      } else if (k === "o") {
        e.preventDefault();
        // StartPage / TopBar handle dialog; emit via custom event
        window.dispatchEvent(new CustomEvent("incask:file-open"));
      } else if (k === "s" && !e.shiftKey) {
        if (!session || session.readOnly) return;
        e.preventDefault();
        if (session.path) saveFile().catch(() => {});
        else window.dispatchEvent(new CustomEvent("incask:file-save-as"));
      } else if (k === "s" && e.shiftKey) {
        if (!session || session.readOnly) return;
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("incask:file-save-as"));
      } else if (k === "w") {
        if (!session) return;
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("incask:file-close"));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [page.name, session, newFile, saveFile]);

  const value = useMemo<Ctx>(
    () => ({
      ready, loadError, info, settings, updateSettings, refreshSettings, gateway, recheckGateway,
      page, go, session, view, setView, settingsOpen, setSettingsOpen, settingsSection, setSettingsSection,
      newFile, openFile, saveFile, saveFileAs, closeFile, recoverFile, markDirty, noteSession,
      fullscreen, setFullscreen, incaskPath, setIncaskPath, toast, reload,
      projects, refreshProjects, activeProject, setActiveProject, jobs, exportOpen, setExportOpen,
    }),
    [
      ready, loadError, info, settings, updateSettings, refreshSettings, gateway, recheckGateway,
      page, go, session, view, setView, settingsOpen, settingsSection,
      newFile, openFile, saveFile, saveFileAs, closeFile, recoverFile, markDirty, noteSession,
      fullscreen, setFullscreen, incaskPath, toast, reload,
      projects, refreshProjects, activeProject, setActiveProject, jobs, exportOpen,
    ],
  );

  return (
    <AppCtx.Provider value={value}>
      {children}
      {toastMsg && <div className="toast" role="status">{toastMsg}</div>}
    </AppCtx.Provider>
  );
}

export function useApp(): Ctx {
  const c = useContext(AppCtx);
  if (!c) throw new Error("useApp outside AppProvider");
  return c;
}

function initialPage(): Page {
  if (!api.mock) return { name: "start" };
  const p = new URLSearchParams(location.search).get("page");
  if (p === "report" || p === "data" || p === "model") return { name: "document", view: usableView(p) };
  if (p === "start" || p === "setup") return { name: p };
  return { name: "start" };
}
