import { useEffect, useState } from "react";
import { X } from "lucide-react";
import type { UpdateInfo } from "./lib/types";
import { UpdateDialog } from "./components/UpdateDialog";
import { IncaskDialog } from "./components/IncaskDialog";
import { AppTopBar } from "./components/AppTopBar";
import { LeftRail } from "./components/LeftRail";
import { api } from "./lib/api";
import { th } from "./i18n/th";
import { useApp } from "./state";
import { ErrorState, Logo, Modal, SkeletonList } from "./components/ui";
import SetupPage from "./pages/Setup";
import StartPage from "./pages/StartPage";
import ModelView from "./pages/ModelView";
import { AnalysisRunBar } from "./components/AnalysisRun";
import DataView from "./pages/DataView";
import ReportView from "./pages/ReportView";
import AppSettingsPage from "./pages/AppSettings";

export default function App() {
  const app = useApp();
  const { page, ready, loadError, session, settingsOpen, setSettingsOpen, settingsSection } = app;
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [updateOpen, setUpdateOpen] = useState(false);

  useEffect(() => {
    if (!ready || !app.settings.setupDone || !app.settings.autoCheckUpdate || api.mock) return;
    const t = setTimeout(() => { api.checkUpdate().then((u) => u.available && setUpdate(u)).catch(() => {}); }, 4000);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready, app.settings.setupDone]);

  const badge = api.mock && <span className="mock-badge">{th.mock}</span>;

  if (loadError) {
    return (
      <div className="setup" style={{ flexDirection: "column", alignItems: "center", gap: 20 }}>
        <Logo />
        <div style={{ maxWidth: 520, width: "100%" }}><ErrorState message={loadError} onRetry={app.reload} /></div>
        {badge}
      </div>
    );
  }

  if (!ready) {
    return (
      <div className="app shell-v2" aria-busy="true">
        <main className="main" style={{ padding: 40 }}><SkeletonList rows={3} h={72} /></main>
      </div>
    );
  }

  if (page.name === "setup") {
    return (
      <div className="app">
        <SetupPage />
        {badge}
      </div>
    );
  }

  return (
    <div className="app shell-v2">
      {!app.fullscreen && <AppTopBar />}
      <div className="shell-body">
        {session && !app.fullscreen && <LeftRail />}
        <main className="main">
          {update && !updateOpen && (
            <div className="banner info" role="status">
              <span>มี IncAsk เวอร์ชันใหม่ <b className="mono">{update.version}</b> (ตอนนี้ใช้ {update.currentVersion})</span>
              <button className="btn btn-primary" onClick={() => setUpdateOpen(true)}>อัปเดต</button>
              <button className="icon-btn" aria-label="ซ่อนการแจ้งเตือนอัปเดต" onClick={() => setUpdate(null)}><X size={16} strokeWidth={1.8} /></button>
            </div>
          )}
          {updateOpen && update && <UpdateDialog info={update} onClose={() => setUpdateOpen(false)} />}
          {page.name === "start" && <StartPage />}
          {page.name === "document" && session && page.view === "report" && (
            <ReportView present={app.fullscreen} onPresentChange={app.setFullscreen} />
          )}
          {page.name === "document" && session && page.view === "data" && <DataView />}
          {page.name === "document" && session && page.view === "model" && <ModelView />}
          {session && !app.fullscreen && <AnalysisRunBar />}
        </main>
      </div>
      {settingsOpen && (
        <Modal title={th.appSettings} onClose={() => setSettingsOpen(false)} width={920} subtitle="ใช้กับทุกไฟล์ในเครื่องนี้">
          <div className="settings-dialog-body">
            <AppSettingsPage section={settingsSection} dialog />
          </div>
        </Modal>
      )}
      {app.incaskPath && <IncaskDialog path={app.incaskPath} onClose={() => app.setIncaskPath(null)} />}
      {badge}
    </div>
  );
}
