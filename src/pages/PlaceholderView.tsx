import type { DocView } from "../state";
import { th } from "../i18n/th";

const COPY: Record<DocView, { title: string; body: string }> = {
  report: {
    title: th.viewReport,
    body: "ผืนผ้าใบรายงานจะมาในขั้นที่ 5 — ตอนนี้เป็นโครงเปล่าตามแถบซ้าย",
  },
  data: {
    title: th.viewData,
    body: "ตารางข้อมูลและแผงฟิลด์จะมาในขั้นที่ 3",
  },
  model: {
    title: th.viewModel,
    body: "ผืนผ้าใบตารางและเส้นเชื่อมจะมาในขั้นที่ 2",
  },
};

export default function PlaceholderView({ view }: { view: DocView }) {
  const c = COPY[view];
  return (
    <div className="view-placeholder" data-view={view}>
      <div className="view-placeholder-inner">
        <h1 className="page-title">{c.title}</h1>
        <p className="muted">{c.body}</p>
      </div>
    </div>
  );
}
