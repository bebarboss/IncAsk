// แถบซ้าย 72px (SPEC_v2 §3): แสดงผล / ข้อมูล / โมเดล + เฟืองตั้งค่า
import { BarChart3, Database, Settings as SettingsIcon, Waypoints } from "lucide-react";
import { th } from "../i18n/th";
import { REPORT_ENABLED, useApp, type DocView } from "../state";

const VIEWS: { id: DocView; label: string; Icon: typeof BarChart3 }[] = [
  { id: "report", label: th.viewReport, Icon: BarChart3 },
  { id: "data", label: th.viewData, Icon: Database },
  { id: "model", label: th.viewModel, Icon: Waypoints },
].filter((v) => REPORT_ENABLED || v.id !== "report") as { id: DocView; label: string; Icon: typeof BarChart3 }[];

export function LeftRail() {
  const { view, setView, setSettingsOpen } = useApp();
  return (
    <aside className="left-rail" aria-label="มุมมอง">
      <nav className="left-rail-nav" aria-label="มุมมองงาน">
        {VIEWS.map(({ id, label, Icon }) => (
          <button
            key={id}
            className={`rail-item${view === id ? " selected" : ""}`}
            aria-current={view === id ? "page" : undefined}
            aria-label={label}
            onClick={() => setView(id)}
          >
            <Icon size={22} strokeWidth={1.8} aria-hidden="true" />
            <span>{label}</span>
          </button>
        ))}
      </nav>
      <div className="left-rail-bottom">
        <button
          className="rail-item"
          aria-label={th.appSettings}
          title={th.appSettings}
          onClick={() => setSettingsOpen(true)}
        >
          <SettingsIcon size={22} strokeWidth={1.8} aria-hidden="true" />
          <span>{th.settingsShort}</span>
        </button>
      </div>
    </aside>
  );
}
