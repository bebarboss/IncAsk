// In-memory mock backend used by `npm run dev` in a browser or INCASK_MOCK=1 (SPEC §15).
// Never touches the network. Preview helpers in the URL:
//   ?page=setup|import|classify|results|summary|settings|app|usage   ?gateway=down

import type { Backend, DrillCell, EventMap, EventName } from "./api";
import { createModelStore } from "./mockModel";
import type {
  AnalysisRunProgress,
  AnalysisDraft,
  DocColumn,
  ClassifyProgress,
  DocChatResult,
  DocTableDescribe,
  DocTableImportResult,
  DocTablePage,
  DocTableQuery,
  DocTableSummary,
  FileSession,
  GatewayInfo,
  GatewayStatus,
  ImportPreview,
  KeyUsage,
  Project,
  RecentFile,
  RecentItem,
  RecoverableFile,
  ReportPage,
  PivotQueryV2,
  ReportVisual,
  ReportVisualInput,
  ReportVisualPatch,
  Role,
  Service,
  Settings,
  TaxonomyRow,
  TicketRow,
} from "./types";
import { chartsJs, drillJs, fieldValuesJs, pivotJs } from "./pivotjs";
import { pivotRowsLocal } from "./reportPivot";
import type { SavedView } from "./types";
import { DEFAULT_GATEWAY_URL, MODEL_IDS, PROJECT_COLORS, SERVICE_COLORS } from "./gateway";

let mockAnalysisCancel = false;

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** C01, C02 … in table order, like taxonomy.rs */
function recode(rows: TaxonomyRow[]): TaxonomyRow[] {
  return rows.map((r, i) => ({ ...r, code: `C${String(i + 1).padStart(2, "0")}` }));
}
const RESERVED = ["เซอร์วิส", "service", "คำอธิบาย", "description", "ตัวอย่าง", "example", "examples"];
function checkColumns(cols: string[]) {
  const c = cols.map((x) => x.trim());
  if (!c.length || c.some((x) => !x)) throw { code: "invalid_columns", message: "ต้องมีคอลัมน์หมวดหมู่อย่างน้อย 1 คอลัมน์ และห้ามเว้นชื่อว่าง" };
  const r = c.find((x) => RESERVED.includes(x.toLowerCase()));
  if (r) throw { code: "invalid_columns", message: `"${r}" เป็นชื่อคอลัมน์พิเศษ ใช้เป็นคอลัมน์หมวดหมู่ไม่ได้` };
  if (new Set(c.map((x) => x.toLowerCase())).size !== c.length) throw { code: "invalid_columns", message: "ชื่อคอลัมน์ซ้ำกัน" };
}
function cleanName(name: string): string {
  const n = name.split(/\s+/).filter(Boolean).join(" ");
  if (!n) throw { code: "invalid_name", message: "ใส่ชื่อโปรเจกต์ก่อน" };
  if ([...n].length > 60) throw { code: "invalid_name", message: "ชื่อโปรเจกต์ยาวได้ไม่เกิน 60 ตัวอักษร" };
  return n;
}
const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));
type Listener = (p: unknown) => void;

/** deterministic PRNG so the mock data looks the same on every reload */
function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const COLS = ["หัวข้อหลัก", "หัวข้อย่อย"];
const MONTHS = ["2026-08", "2026-09", "2026-10"];

// [main, sub, description, examples]
const TAXONOMY: Record<string, [string, string, string, string][]> = {
  Internet: [
    ["การเชื่อมต่อ", "เน็ตหลุดเป็นช่วง", "ใช้งานได้แต่หลุดเป็นระยะ กลับมาใช้ได้เอง", "เน็ตหลุดทุกคืน, ประชุมแล้วหลุด"],
    ["การเชื่อมต่อ", "ไม่มีอินเทอร์เน็ต", "ใช้งานไม่ได้เลยต่อเนื่อง ไม่กลับมาเอง", "เช้านี้ใช้เน็ตไม่ได้ทั้งบ้าน"],
    ["การเชื่อมต่อ", "สัญญาณไฟเบอร์ขาด", "ไฟ LOS แดงหรือสายไฟเบอร์เสียหาย", "ไฟ LOS กะพริบแดง"],
    ["ความเร็ว", "ความเร็วต่ำกว่าแพ็กเกจ", "วัดความเร็วได้ต่ำกว่าที่สมัครอย่างชัดเจน", "สมัคร 1 Gbps วัดได้ 200"],
    ["ความเร็ว", "Wi-Fi ช้า", "ช้าเฉพาะผ่าน Wi-Fi ต่อสาย LAN ปกติ", "ห้องนอนเน็ตช้ามาก"],
    ["ความเร็ว", "เล่นเกมแล้วแลค", "ปิงสูงหรือกระตุกเฉพาะเกมออนไลน์", "เล่นเกมปิงพุ่ง"],
    ["บริการติดตั้ง", "ย้ายจุดติดตั้ง", "ขอย้ายที่อยู่หรือตำแหน่งติดตั้ง", "ย้ายไปบ้านใหม่ปลายเดือน"],
    ["บริการติดตั้ง", "นัดช่างไม่ได้", "ช่างไม่มาตามนัดหรือนัดคิวไม่ได้", "ช่างนัดแล้วไม่มา"],
    ["บริการติดตั้ง", "ติดตั้งใหม่ล่าช้า", "สมัครใหม่แล้วยังไม่ได้ติดตั้งตามกำหนด", "สมัครสองอาทิตย์ยังไม่ติดตั้ง"],
  ],
  IPTV: [
    ["คุณภาพภาพ", "ภาพกระตุก/ค้าง", "ภาพค้างหรือกระตุกระหว่างรับชม", "ดูบอลแล้วภาพค้าง"],
    ["คุณภาพภาพ", "ไม่มีสัญญาณภาพ", "จอดำหรือขึ้นไม่มีสัญญาณ", "เปิดทีวีขึ้นจอดำ"],
    ["คุณภาพภาพ", "เสียงไม่ตรงภาพ", "เสียงมาก่อนหรือหลังภาพ", "เสียงมาก่อนภาพ"],
    ["แอปพลิเคชัน", "เข้าสู่ระบบไม่ได้", "ล็อกอินแอปดูทีวีไม่ผ่าน", "ล็อกอินแล้วขึ้น error"],
    ["แอปพลิเคชัน", "แอปค้าง", "แอปค้างหรือปิดเอง", "แอปเด้งออก"],
    ["แอปพลิเคชัน", "หาช่องไม่เจอ", "หาช่องหรือรายการที่สมัครไม่เจอ", "ช่องกีฬาหายไป"],
  ],
  Mobile: [
    ["บิลและค่าบริการ", "บริการเสริมไม่ได้สมัคร", "ถูกเก็บค่าบริการเสริมที่ไม่ได้สมัคร", "โดนตัดเงินค่าบริการเสริม"],
    ["บิลและค่าบริการ", "ยอดบิลผิด", "ยอดเรียกเก็บไม่ตรงแพ็กเกจ", "บิลสูงกว่าปกติ"],
    ["บิลและค่าบริการ", "ชำระแล้วยังโดนระงับ", "จ่ายแล้วแต่บริการยังถูกระงับ", ""],
    ["สัญญาณ", "สัญญาณอ่อนในอาคาร", "สัญญาณอ่อนเฉพาะในตึกหรือบางชั้น", "ในคอนโดสัญญาณหาย"],
    ["สัญญาณ", "ใช้อินเทอร์เน็ตมือถือไม่ได้", "โทรได้แต่ใช้เน็ตมือถือไม่ได้", "ซิมใหม่ใช้เน็ตไม่ได้"],
    ["สัญญาณ", "โทรแล้วสายหลุด", "", "คุยอยู่สายตัด"],
  ],
  "Fixed Line": [
    ["สายโทรศัพท์", "ไม่มีสัญญาณ", "ยกหูแล้วเงียบ ไม่มีเสียงสัญญาณ", "โทรศัพท์บ้านเงียบ"],
    ["สายโทรศัพท์", "เสียงรบกวน", "มีเสียงซ่าหรือเสียงแทรก", "โทรเข้ามีเสียงซ่า"],
    ["สายโทรศัพท์", "โทรออกต่างประเทศไม่ได้", "โทรในประเทศได้แต่ต่างประเทศไม่ได้", "โทรไปญี่ปุ่นไม่ติด"],
  ],
};

// monthly counts per (service, main category) — Aug, Sep, Oct (from the design)
const VOLUME: Record<string, Record<string, number[]>> = {
  Internet: { "การเชื่อมต่อ": [148, 163, 201], "ความเร็ว": [97, 102, 96], "บริการติดตั้ง": [41, 38, 45] },
  IPTV: { "คุณภาพภาพ": [66, 71, 58], "แอปพลิเคชัน": [29, 35, 52] },
  Mobile: { "บิลและค่าบริการ": [88, 79, 84], "สัญญาณ": [54, 61, 73] },
  "Fixed Line": { "สายโทรศัพท์": [23, 19, 17] },
};

const SERVICE_DEFS: [string, string][] = [["Internet", "#2F6FB0"], ["IPTV", "#7B4FB0"], ["Mobile", "#C2631A"], ["Fixed Line", "#5B6270"]];
const CUSTOMERS = ["คุณสมชาย ก.", "คุณวิภา ส.", "คุณอนันต์ ป.", "คุณนภา ร.", "คุณธนา จ.", "คุณปิยะ ม.", "คุณกมล ท.", "คุณศิริ บ."];
const CHANNELS = ["โทร", "แชต", "อีเมล", "โทร", "แชต"];
const STATUS = ["ปิดแล้ว", "รอดำเนินการ", "กำลังตรวจสอบ", "ส่งช่าง", "รอนัดหมาย"];
const FILLERS = ["ลูกค้าแจ้งว่า", "แจ้งซ้ำจากครั้งก่อน", "ขอให้ติดต่อกลับ", "เป็นตั้งแต่เมื่อวาน", "รีสตาร์ทแล้วไม่หาย"];

const PREVIEW_HEADERS = ["เลขอินซิเดนต์", "วันที่แจ้ง", "ชื่อลูกค้า", "เซอร์วิส", "หัวข้อ", "รายละเอียดปัญหา", "ช่องทาง", "สถานะ"];
const PREVIEW_ROWS = [
  ["INC0102341", "01/10/2569", "คุณสมชาย ก.", "Internet", "เน็ตหลุด", "อินเทอร์เน็ตหลุดทุกคืนช่วงสองทุ่ม รีสตาร์ทเราเตอร์แล้วไม่หาย", "โทร", "ปิดแล้ว"],
  ["INC0102342", "01/10/2569", "คุณวิภา ส.", "IPTV", "ภาพกระตุก", "ดูช่องกีฬาแล้วภาพค้างเป็นช่วงๆ เสียงมาก่อนภาพ", "แชต", "รอดำเนินการ"],
  ["INC0102343", "01/10/2569", "คุณอนันต์ ป.", "Mobile", "บิลผิด", "ค่าบริการเดือนนี้สูงกว่าปกติ มีแพ็กเกจเสริมที่ไม่ได้สมัคร", "โทร", "ปิดแล้ว"],
  ["INC0102344", "02/10/2569", "คุณนภา ร.", "Internet", "ความเร็วต่ำ", "สมัครแพ็กเกจ 1 Gbps แต่วัดผ่าน Wi-Fi ได้ไม่ถึงครึ่ง", "อีเมล", "กำลังตรวจสอบ"],
  ["INC0102345", "02/10/2569", "คุณธนา จ.", "Fixed Line", "โทรออกไม่ได้", "โทรศัพท์บ้านไม่มีสัญญาณ ยกหูแล้วเงียบ", "โทร", "ส่งช่าง"],
  ["INC0102346", "02/10/2569", "คุณปิยะ ม.", "Mobile", "สัญญาณอ่อน", "ในตึกที่ทำงานสัญญาณ 4G ขึ้นแค่ขีดเดียว", "แชต", "รอดำเนินการ"],
  ["INC0102347", "03/10/2569", "คุณกมล ท.", "IPTV", "เข้าแอปไม่ได้", "ล็อกอินแอปดูทีวีแล้วขึ้นข้อความผิดพลาด", "โทร", "ปิดแล้ว"],
  ["INC0102348", "03/10/2569", "คุณศิริ บ.", "Internet", "ย้ายที่ติดตั้ง", "ต้องการย้ายจุดติดตั้งไปบ้านใหม่ปลายเดือน", "โทร", "รอนัดหมาย"],
];
const SOLUTIONS = ["แนะนำให้ล้างแคชแล้วใช้งานได้", "ตรวจสอบและเปิด Incident INC0045123 ให้ทีมระบบ", "รีสตาร์ทเครื่องแล้วปกติ", "อ้างอิง INC0044871 รอทีมแก้ไข", "แนะนำวิธีตั้งค่าใหม่"];
const PREVIEW_ROLES: Role[] = ["ticket", "date", "none", "service", "problem", "problem", "none", "none"];

interface ProjectData {
  project: Project;
  services: Service[];
  taxonomy: TaxonomyRow[];
  tickets: (TicketRow & { humanExtra?: Record<string, string> })[];
}

function buildProject(project: Project, scale: number, seed: number, serviceNames: string[]): ProjectData {
  const r = rng(seed);
  const pick = <T>(a: T[]) => a[Math.floor(r() * a.length)];
  const services: Service[] = SERVICE_DEFS.filter(([n]) => serviceNames.includes(n)).map(([name, color], i) => ({
    id: `${project.id}-svc-${i}`, name, color, columns: [...COLS], taxonomyVersion: 1, sort: i,
  }));
  const taxonomy: TaxonomyRow[] = [];
  let code = 1;
  for (const s of services) {
    TAXONOMY[s.name].forEach(([main, sub, description, examples], i) => {
      taxonomy.push({
        id: `${s.id}-t${i}`, serviceId: s.id, code: `C${String(code++).padStart(2, "0")}`,
        values: { [COLS[0]]: main, [COLS[1]]: sub }, description, examples,
      });
    });
  }
  const tickets: TicketRow[] = [];
  let no = 100000 + Math.floor(seed % 5000);
  for (const s of services) {
    for (const [main, counts] of Object.entries(VOLUME[s.name])) {
      const subs = TAXONOMY[s.name].filter((t) => t[0] === main);
      counts.forEach((n, mi) => {
        const month = MONTHS[mi];
        const count = Math.max(1, Math.round(n * scale));
        for (let k = 0; k < count; k++) {
          const [, sub, desc, ex] = pick(subs);
          const day = 1 + Math.floor(r() * 28);
          const date = `${month}-${String(day).padStart(2, "0")}`;
          const roll = r();
          const source = roll < 0.006 ? "error" : roll < 0.03 ? "human" : roll < 0.11 ? "cache" : "ai";
          const conf = source === "error" ? null : source === "human" ? 1 : roll > 0.92 ? 0.45 + r() * 0.24 : 0.72 + r() * 0.27;
          const topic = ex ? ex.split(",")[0].trim() : sub;
          const detail = `${pick(FILLERS)} ${desc || sub}`.trim();
          const ticketNo = `INC0${no++}`;
          const fields = source === "error" ? {} : { [COLS[0]]: main, [COLS[1]]: sub };
          const humanFrom = source === "human" ? subs.find((t) => t[1] !== sub) ?? subs[0] : null;
          tickets.push({
            id: `${project.id}-${ticketNo}`,
            ticketNo,
            date,
            month,
            service: s.name,
            problemText: `หัวข้อ: ${topic}, รายละเอียดปัญหา: ${detail}`,
            fields,
            aiFields: humanFrom ? { [COLS[0]]: humanFrom[0], [COLS[1]]: humanFrom[1] } : source === "error" ? null : { ...fields },
            confidence: conf,
            reason: source === "error" ? "AI ตอบหมวดที่ไม่อยู่ในรายการ 2 ครั้ง" : `ข้อความพูดถึง${sub}`,
            source,
            // ต้นเหตุ: mostly program for outages/errors, user for usage questions, some unclear
            cause: source === "error" ? null : roll > 0.97 ? null : r() < 0.15 ? "unclear" : /ติดตั้ง|บิล|รหัส|ตั้งค่า|แพ็กเกจ/.test(main + sub) ? (r() < 0.75 ? "user" : "program") : r() < 0.7 ? "program" : "user",
            sourceRow: {
              "เลขอินซิเดนต์": ticketNo,
              "วันที่แจ้ง": `${String(day).padStart(2, "0")}/${month.slice(5)}/${Number(month.slice(0, 4)) + 543}`,
              "ชื่อลูกค้า": pick(CUSTOMERS),
              "เซอร์วิส": s.name,
              "หัวข้อ": topic,
              "รายละเอียดปัญหา": detail,
              "ช่องทาง": pick(CHANNELS),
              "สถานะ": pick(STATUS),
              "Solution": pick(SOLUTIONS),
            },
          });
        }
      });
    }
  }
  tickets.sort((a, b) => b.date.localeCompare(a.date) || b.ticketNo.localeCompare(a.ticketNo));
  return { project, services, taxonomy, tickets };
}

export function createMockBackend(): Backend {
  const listeners = new Map<string, Set<Listener>>();
  const emit = <E extends EventName>(e: E, p: EventMap[E]) => listeners.get(e)?.forEach((cb) => cb(p));
  const insights: (import("./types").Insight & { projectId: string })[] = [];
  const causeCfg: Record<string, import("./types").CauseConfig> = {};
  const condMatches = (r: { col: string; op: string; value: string }, t: TicketRow) => {
    const v = String(t.sourceRow[r.col] ?? "").trim().toLowerCase();
    if (r.op === "empty") return !v;
    return r.value.split("|").map((w) => w.trim().toLowerCase()).filter(Boolean).some((w) => r.op === "eq" ? v === w : r.op === "contains" ? v.includes(w) : v.startsWith(w));
  };
  const mockAi = (name: string, text: string) => (/ไม่ได้|error|ล่ม|ช้า/i.test(text) ? `${name}: สูง` : `${name}: ต่ำ`);
  /** mock of the AI following "เพิ่ม column ชื่อ X ใส่ "A" ... ไม่ใช่ "B"" in the instructions */
  const instrExtra = (instructions: string, t: TicketRow): Record<string, string> => {
    const name = /(?:column|คอลัมน์)\s*(?:ใหม่\s*)?ชื่อ\s*"?([^\s"]+)"?/i.exec(instructions)?.[1];
    if (!name) return {};
    const vals = [...instructions.matchAll(/"([^"]+)"/g)].map((m) => m[1]).filter((v) => v !== name);
    const low = instructions.toLowerCase();
    const named = Object.keys(t.sourceRow).filter((c) => c.length >= 3 && low.includes(c.toLowerCase()));
    const text = (named.length ? named.map((c) => t.sourceRow[c]).join(" ") : t.problemText).toLowerCase();
    const hit = /incident|\binc/.test(text);
    return { [name]: (hit ? vals[0] : vals[1]) ?? (hit ? "ใช่" : "ไม่ใช่") };
  };
  const decideExtra = (cfg: import("./types").CauseConfig | undefined, t: TicketRow): Record<string, string> => {
    const out: Record<string, string> = {};
    for (const f of cfg?.fields ?? []) {
      const v = f.rules.find((r) => condMatches(r, t))?.output ?? (f.ai ? mockAi(f.name, t.problemText) : "") ?? "";
      const val = v || f.default;
      if (val) out[f.name] = val;
    }
    return { ...instrExtra(cfg?.instructions ?? "", t), ...out };
  };
  const params = new URLSearchParams(typeof location !== "undefined" ? location.search : "");
  const gatewayDown = params.get("gateway") === "down";

  let settings: Settings = {
    theme: "light",
    font: "looped",
    userName: "Somchai",
    setupDone: params.get("page") !== "setup",
    gatewayUrl: DEFAULT_GATEWAY_URL,
    model: "godev1",
    concurrency: 8,
    batchSize: 10,
    updateUrl: "",
    autoCheckUpdate: true,
    sidebarCollapsed: false,
    lastProjectId: "cc-a",
    lastTestAt: Date.now() - 86_400_000,
    lastTestOk: true,
    lastTestModel: "godev1",
    chatModel: "godev1",
    recentFiles: [
      { path: "\\\\fileserver\\team\\CallCenter_2569.incask", name: "CallCenter_2569.incask", tableCount: 4, modifiedAt: Date.now() - 3_600_000 },
      { path: "C:\\Users\\navarin\\Documents\\NOC_Q4_2569.incask", name: "NOC_Q4_2569.incask", tableCount: 3, modifiedAt: Date.now() - 86_400_000 },
      { path: "C:\\Users\\somchai\\Desktop\\Branch_Ticket_2569.incask", name: "Branch_Ticket_2569.incask", tableCount: 2, modifiedAt: Date.now() - 172_800_000 },
    ],
  };
  let fileSession: FileSession | null = null;
  const model = createModelStore();
  const uiStates: Record<string, unknown> = {};
  const pageParam = params.get("page");
  if (pageParam === "model" || pageParam === "data" || pageParam === "report") {
    model.seed("callcenter");
    fileSession = {
      path: "\\\\fileserver\\team\\CallCenter_2569.incask",
      name: "CallCenter_2569.incask",
      dirty: false,
      readOnly: false,
      lockedBy: null,
      tableCount: model.count(),
    };
  }
  const needFile = () => {
    if (!fileSession) throw { code: "no_session", message: "ยังไม่ได้เปิดไฟล์" };
  };
  const touchFile = (): FileSession => {
    needFile();
    if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
    fileSession = { ...fileSession!, dirty: true, tableCount: model.count() };
    return sessionDto();
  };
  let recoverable: RecoverableFile[] = params.get("recover") === "1"
    ? [{ id: "rec-demo", path: "\\\\fileserver\\team\\CallCenter_2569.incask", name: "CallCenter_2569.incask", tableCount: 4, modifiedAt: Date.now() - 600_000 }]
    : [];
  const touchRecent = (path: string, name: string, tableCount: number) => {
    const entry: RecentFile = { path, name, tableCount, modifiedAt: Date.now() };
    settings.recentFiles = [entry, ...settings.recentFiles.filter((r) => r.path.toLowerCase() !== path.toLowerCase())].slice(0, 20);
  };
  const sessionDto = (): FileSession => clone(fileSession!);

  // ---------------------------------------------------------------- v2 .incask document (tables / report)
  type MockDocTable = DocTableSummary & { rows: Record<string, string>[] };
  const docTables: MockDocTable[] = [
    {
      id: "t_incidents",
      name: "อินซิเดนต์",
      kind: "import",
      rowCount: 1284,
      box: { x: 80, y: 100, w: 240, h: 280 },
      columns: [
        { name: "เลขอินซิเดนต์", kind: "text", key: true },
        { name: "วันที่แจ้ง", kind: "date" },
        { name: "เซอร์วิส", kind: "text" },
        { name: "หัวข้อ", kind: "text" },
        { name: "รายละเอียดปัญหา", kind: "text" },
      ],
      rows: PREVIEW_ROWS.map((r) =>
        Object.fromEntries(PREVIEW_HEADERS.map((h, i) => [h, r[i] ?? ""])),
      ),
    },
    {
      id: "t_solutions",
      name: "วิธีแก้",
      kind: "import",
      rowCount: 842,
      box: { x: 420, y: 80, w: 220, h: 220 },
      columns: [
        { name: "เลขอินซิเดนต์", kind: "text", key: true },
        { name: "วิธีแก้", kind: "text" },
        { name: "ทีมรับผิดชอบ", kind: "text" },
      ],
      rows: PREVIEW_ROWS.slice(0, 6).map((r, i) => ({
        "เลขอินซิเดนต์": r[0],
        "วิธีแก้": SOLUTIONS[i % SOLUTIONS.length],
        "ทีมรับผิดชอบ": ["NOC", "Field", "L2 Support"][i % 3],
      })),
    },
    {
      id: "t_analysis",
      name: "วิเคราะห์หมวดหมู่",
      kind: "analysis",
      rowCount: 1284,
      box: { x: 200, y: 360, w: 260, h: 240 },
      columns: [
        { name: "เลขอินซิเดนต์", kind: "text" },
        { name: "วันที่แจ้ง", kind: "date" },
        { name: "เซอร์วิส", kind: "text" },
        { name: "หัวข้อหลัก", kind: "text" },
        { name: "หัวข้อย่อย", kind: "text" },
        { name: "ความมั่นใจ", kind: "number" },
      ],
      rows: PREVIEW_ROWS.map((_, i) => ({
        "เลขอินซิเดนต์": `INC${1000000 + i}`,
        "วันที่แจ้ง": "2026-10-01",
        "เซอร์วิส": ["Internet", "IPTV", "Mobile"][i % 3],
        "หัวข้อหลัก": ["การเชื่อมต่อ", "คุณภาพภาพ", "บิลและค่าบริการ"][i % 3],
        "หัวข้อย่อย": ["เน็ตหลุด", "ภาพกระตุก", "บิลผิด"][i % 3],
        "ความมั่นใจ": String(0.72 + (i % 5) * 0.05),
      })),
    },
  ];
  const reportPages: ReportPage[] = [
    { id: "pg-summary", name: "สรุปภาพรวม", sort: 0, width: 1280, height: 720 },
    { id: "pg-detail", name: "รายละเอียด", sort: 1, width: 1280, height: 720 },
  ];
  let reportVisuals: ReportVisual[] = [
    {
      id: "vis-1",
      pageId: "pg-summary",
      type: "card",
      title: "จำนวนอินซิเดนต์",
      x: 40,
      y: 40,
      w: 200,
      h: 120,
      fieldsJson: { measure: "count", table: "t_incidents" },
      formatJson: { value: "1,284" },
    },
    {
      id: "vis-2",
      pageId: "pg-summary",
      type: "pivot",
      title: "อินซิเดนต์ตามเซอร์วิส",
      x: 280,
      y: 40,
      w: 520,
      h: 320,
      fieldsJson: { table: "t_incidents", rows: ["เซอร์วิส"], values: ["count"] },
      formatJson: { heat: true },
    },
    {
      id: "vis-3",
      pageId: "pg-summary",
      type: "donut",
      title: "สัดส่วนหมวดหมู่",
      x: 840,
      y: 40,
      w: 360,
      h: 320,
      fieldsJson: { table: "t_analysis", legend: "หัวข้อหลัก", values: ["count"] },
      formatJson: {},
    },
    {
      id: "vis-slicer",
      pageId: "pg-summary",
      type: "slicer",
      title: "เซอร์วิส",
      x: 40,
      y: 200,
      w: 200,
      h: 200,
      fieldsJson: { table: "t_incidents", field: "เซอร์วิส" },
      formatJson: { slicerMode: "list" },
    },
    {
      id: "vis-4",
      pageId: "pg-detail",
      type: "table",
      title: "ตารางอินซิเดนต์",
      x: 40,
      y: 40,
      w: 900,
      h: 400,
      fieldsJson: { table: "t_incidents", columns: ["เลขอินซิเดนต์", "วันที่แจ้ง", "เซอร์วิส", "หัวข้อ"] },
      formatJson: {},
    },
  ];
  const genTableRows = (tableId: string, count: number): Record<string, string>[] => {
    const base = docTables.find((t) => t.id === tableId);
    if (!base) return [];
    const out: Record<string, string>[] = [];
    for (let i = 0; i < count; i++) {
      const src = base.rows[i % base.rows.length];
      const row: Record<string, string> = {};
      for (const c of base.columns) {
        if (c.name === "เลขอินซิเดนต์" && i >= base.rows.length) {
          row[c.name] = `INC0${102400 + i}`;
        } else if (c.name === "วันที่แจ้ง" && i >= base.rows.length) {
          row[c.name] = `${String((i % 28) + 1).padStart(2, "0")}/10/2569`;
        } else {
          row[c.name] = src?.[c.name] ?? "";
        }
      }
      out.push(row);
    }
    return out;
  };
  const tableRowCache: Record<string, Record<string, string>[]> = {};
  const allRows = (tableId: string) => {
    const t = docTables.find((x) => x.id === tableId);
    if (!t) return [];
    if (!tableRowCache[tableId]) tableRowCache[tableId] = genTableRows(tableId, t.rowCount);
    return tableRowCache[tableId];
  };

  let gateway: GatewayInfo = {
    groupName: "Gosoft Agent Gateway",
    url: DEFAULT_GATEWAY_URL,
    defaultUrl: DEFAULT_GATEWAY_URL,
    hasKey: params.get("page") !== "setup",
    keyLast4: params.get("page") !== "setup" ? "x7Kp" : null,
    model: "godev1",
    lastTestAt: settings.lastTestAt,
    lastTestOk: settings.lastTestOk,
  };
  const status = (): GatewayStatus =>
    gatewayDown
      ? { state: "unreachable", message: "ต่อ Gateway ไม่ได้ กรุณาต่อ VPN บริษัทแล้วลองใหม่", checkedAt: Date.now() }
      : { state: "ok", message: null, checkedAt: Date.now() };

  const data: Record<string, ProjectData> = {};
  const lazy = (id: string): ProjectData => {
    if (!data[id]) {
      const p = projects.find((x) => x.id === id);
      if (!p) throw { code: "not_found", message: "ไม่พบโปรเจกต์" };
      // projects created in this session start empty, like a fresh .sqlite
      const def = PROJECT_DEFS[id] ?? { scale: 0, seed: 1, services: [] };
      data[id] = buildProject(p, def.scale, def.seed, def.services);
    }
    return data[id];
  };
  const projects: Project[] = [
    { id: "cc-a", name: "Call Center A", color: "#217346", sort: 0 },
    { id: "cc-b", name: "Call Center B", color: "#B4530A", sort: 1 },
    { id: "noc", name: "NOC Incident", color: "#4A5A7A", sort: 2 },
  ];
  const PROJECT_DEFS: Record<string, { scale: number; seed: number; services: string[] }> = {
    "cc-a": { scale: 1, seed: 17, services: ["Internet", "IPTV", "Mobile", "Fixed Line"] },
    "cc-b": { scale: 0.45, seed: 29, services: ["Internet", "Mobile"] },
    noc: { scale: 0.2, seed: 41, services: ["Internet", "IPTV", "Fixed Line"] },
  };

  // ---------------------------------------------------------------- simulated classification job
  const jobs: Record<string, ClassifyProgress> = {};
  // the demo project starts mid-run; a commit from the import page starts a fresh run
  const startJob = (projectId: string, fileName = "incident_report_oct2026.xlsx", patternName: string | null = "รีพอร์ตอินซิเดนต์รายเดือน", fresh = false) => {
    jobs[projectId] = {
      runId: `run-${projectId}-${Date.now()}`,
      projectId,
      fileName,
      patternName,
      status: "running",
      total: 4773,
      done: fresh ? 0 : 2984,
      ai: fresh ? 0 : 2516,
      cached: fresh ? 0 : 368,
      low: fresh ? 0 : 97,
      error: fresh ? 0 : 3,
      etaSec: 360,
      concurrency: settings.concurrency,
      recent: [],
    };
  };
  startJob("cc-a");
  const prefs: Record<string, string> = {};
  const lastImportFile: Record<string, string> = {};
  const views: Record<string, SavedView[]> = {};
  const defaultViews = (): SavedView[] => [
    { id: "v1", name: "รายงานประจำเดือน", config: { rows: ["service", "cat:หัวข้อหลัก"], col: "month", value: "count", filters: [], heat: true } },
    { id: "v2", name: "แนวโน้มรายเดือน", config: { rows: ["month"], col: "service", value: "count", filters: [], heat: false } },
    { id: "v3", name: "เฉพาะ Internet", config: { rows: ["cat:หัวข้อหลัก", "cat:หัวข้อย่อย"], col: "month", value: "count", filters: [{ field: "service", values: ["Internet"] }], heat: true } },
  ];
  const lowThreshold = (projectId: string) => Number(prefs[`${projectId}:low_threshold`] ?? 0.7);
  let patterns: (import("./types").ReportPattern & { projectId: string })[] = [
    { projectId: "cc-b", id: "rp-1", name: "รีพอร์ตอินซิเดนต์รายเดือน", headers: [...PREVIEW_HEADERS], roles: { ticket: "เลขอินซิเดนต์", date: "วันที่แจ้ง", service: "เซอร์วิส", problem: ["หัวข้อ", "รายละเอียดปัญหา"] }, dateFormat: "dmy" },
  ];
  const recentFrom = (projectId: string, n: number): RecentItem[] => {
    const t = lazy(projectId).tickets;
    const out: RecentItem[] = [];
    for (let i = 0; i < n; i++) {
      const x = t[Math.floor(Math.random() * t.length)];
      out.push({
        ticketNo: x.ticketNo,
        service: x.service,
        text: x.problemText.replace(/^หัวข้อ: [^,]*, รายละเอียดปัญหา: /, ""),
        category: Object.values(x.fields).join(" › ") || "—",
        low: (x.confidence ?? 1) < 0.7,
        cached: x.source === "cache",
      });
    }
    return out;
  };
  jobs["cc-a"].recent = recentFrom("cc-a", 6);
  setInterval(() => {
    for (const j of Object.values(jobs)) {
      if (j.status !== "running") continue;
      const step = Math.min(j.total - j.done, j.concurrency * 2 + Math.floor(Math.random() * 6));
      j.done += step;
      const cached = Math.round(step * 0.12);
      j.cached += cached;
      j.ai += step - cached;
      if (Math.random() < 0.25) j.low += 1;
      j.etaSec = Math.max(0, Math.round(((j.total - j.done) / Math.max(1, step)) * 0.5));
      j.recent = [...recentFrom(j.projectId, 1), ...j.recent].slice(0, 8);
      if (j.done >= j.total) {
        j.status = "done";
        j.etaSec = 0;
        // the "AI" now follows the saved instructions: refresh the extra columns
        const cfg = causeCfg[j.projectId];
        for (const t of lazy(j.projectId).tickets) {
          if (["error", "unknown_service", "pending"].includes(t.source)) continue;
          t.extra = { ...decideExtra(cfg, t), ...(t.humanExtra ?? {}) };
        }
      }
      emit("classify://progress", clone(j));
    }
  }, 500);

  // ---------------------------------------------------------------- helpers

  // ?budget=high (88%) / ?budget=full (97%) preview the orange / red usage bar
  const spendNow = params.get("budget") === "full" ? 48.5 : params.get("budget") === "high" ? 44.2 : 18.4;
  const keyUsage: KeyUsage = {
    keyAlias: "incask-cc", spend: spendNow, maxBudget: 50, softBudget: 40, budgetDuration: "30d",
    budgetResetAt: "2026-12-01T00:00:00Z", expires: null, tpmLimit: 200_000, rpmLimit: 60, models: [...MODEL_IDS],
  };

  const backend: Backend = {
    mock: true,
    appInfo: async () => ({ version: __APP_VERSION__, dataDir: "%APPDATA%\\IncAsk (mock)", mock: true }),
    getSettings: async () => clone(settings),
    // same rule as Rust merge_settings: URL and test bookkeeping are not changed through saveSettings
    saveSettings: async (s) => {
      await wait(60);
      const keep = settings.lastTestModel === s.model.trim();
      settings = {
        ...clone(s), gatewayUrl: settings.gatewayUrl,
        lastTestAt: keep ? settings.lastTestAt : null, lastTestOk: keep ? settings.lastTestOk : null, lastTestModel: keep ? settings.lastTestModel : null,
      };
      return clone(settings);
    },
    getGateway: async () => clone(gateway),
    setGatewayUrl: async (url) => {
      await wait(150);
      const u = url.trim().replace(/\/+$/, "").replace(/\/v1$/, "");
      if (!/^https:\/\/\S+$/.test(u)) throw { code: "invalid_url", message: "Gateway URL ต้องขึ้นต้นด้วย https:// และไม่มีช่องว่าง" };
      gateway = { ...gateway, url: u, lastTestAt: null, lastTestOk: null };
      settings.gatewayUrl = u;
      return clone(gateway);
    },
    resetGatewayUrl: async () => {
      gateway = { ...gateway, url: DEFAULT_GATEWAY_URL, lastTestAt: null, lastTestOk: null };
      settings.gatewayUrl = DEFAULT_GATEWAY_URL;
      return clone(gateway);
    },
    saveApiKey: async (key) => {
      await wait(150);
      const k = key.trim();
      if (!k.startsWith("sk-")) throw { code: "key_format", message: "Key ต้องขึ้นต้นด้วย sk-" };
      if (/\s/.test(k) || k.length < 12) throw { code: "key_format", message: "รูปแบบ Key ไม่ถูกต้อง (ห้ามมีช่องว่าง)" };
      // keep only what the real backend would expose
      gateway = { ...gateway, hasKey: true, keyLast4: k.slice(-4), lastTestAt: null, lastTestOk: null };
      return clone(gateway);
    },
    removeApiKey: async () => { gateway = { ...gateway, hasKey: false, keyLast4: null }; return clone(gateway); },
    gatewayStatus: async () => status(),
    checkGateway: async () => { await wait(400); const s = status(); emit("gateway-status", s); return s; },
    gatewayModels: async () => {
      await wait(500);
      if (gatewayDown) throw { code: "gateway_unreachable", message: "ต่อ Gateway ไม่ได้ กรุณาต่อ VPN บริษัทแล้วลองใหม่" };
      // mock mode needs no API key: the model list and the test pass without one
      return [...MODEL_IDS];
    },
    testGateway: async (model) => {
      await wait(900);
      const m = model ?? settings.model;
      // godev3 simulates a model this key may not use (403), to exercise "pick another model"
      const forbidden = m === "godev3";
      const ok = !gatewayDown && !forbidden;
      gateway = { ...gateway, lastTestAt: Date.now(), lastTestOk: ok };
      settings = { ...settings, lastTestAt: Date.now(), lastTestOk: ok, lastTestModel: m };
      return {
        model: m, ok, reply: ok ? "GOSOFT LITELLM OK" : null, status: ok ? 200 : forbidden ? 403 : null, elapsedMs: 812, unreachable: gatewayDown,
        error: ok ? null : forbidden ? "ไม่มีสิทธิ์ใช้โมเดลนี้ ตรวจสิทธิ์ Model/Policy และชนิดของ Key กับ Admin" : "ต่อ Gateway ไม่ได้ กรุณาต่อ VPN บริษัทแล้วลองใหม่",
      };
    },
    gatewayKeyUsage: async () => (gatewayDown ? null : clone(keyUsage)),
    checkUpdate: async () => { await wait(600); return { available: false, currentVersion: __APP_VERSION__, version: null, notes: null, date: null }; },
    installUpdate: async () => { throw { code: "update_none", message: "ไม่มีเวอร์ชันใหม่" }; },

    listProjects: async () => { await wait(120); return clone(projects); },
    // same rules as db/projects.rs: trimmed + collapsed spaces, 1–60 chars, unique ignoring case
    createProject: async (name, color) => {
      await wait(120);
      const n = cleanName(name);
      if (projects.some((p) => p.name.toLowerCase() === n.toLowerCase())) throw { code: "duplicate_name", message: `มีโปรเจกต์ชื่อ "${n}" อยู่แล้ว` };
      const id = `p-${Math.random().toString(16).slice(2, 14).padEnd(12, "0")}`;
      const p: Project = { id, name: n, color: color ?? PROJECT_COLORS[projects.length % PROJECT_COLORS.length], sort: projects.length };
      projects.push(p);
      return clone(p);
    },
    updateProject: async (id, patch) => {
      await wait(100);
      const p = projects.find((x) => x.id === id);
      if (!p) throw { code: "not_found", message: "ไม่พบโปรเจกต์" };
      if (patch.name != null) {
        const n = cleanName(patch.name);
        if (projects.some((x) => x.id !== id && x.name.toLowerCase() === n.toLowerCase())) throw { code: "duplicate_name", message: `มีโปรเจกต์ชื่อ "${n}" อยู่แล้ว` };
        p.name = n;
      }
      if (patch.color != null) p.color = patch.color;
      if (data[id]) data[id].project = p;
      return clone(p);
    },
    deleteProject: async (id) => {
      await wait(150);
      const i = projects.findIndex((x) => x.id === id);
      if (i < 0) throw { code: "not_found", message: "ไม่พบโปรเจกต์" };
      projects.splice(i, 1);
      delete data[id];
      delete jobs[id];
      if (settings.lastProjectId === id) settings.lastProjectId = null;
    },
    listServices: async (projectId) => { await wait(80); return clone(lazy(projectId).services); },
    listTaxonomy: async (projectId, serviceId) => clone(recode(lazy(projectId).taxonomy.filter((t) => t.serviceId === serviceId))),
    // same rules as taxonomy.rs (unique names, non-empty columns/cells, codes by order, version bump)
    createService: async (projectId, name, columns, color) => {
      const d = lazy(projectId);
      const n = name.split(/\s+/).filter(Boolean).join(" ");
      if (!n) throw { code: "invalid_name", message: "ชื่อเซอร์วิสต้องยาว 1–60 ตัวอักษร" };
      if (d.services.some((s) => s.name.toLowerCase() === n.toLowerCase())) throw { code: "duplicate_name", message: `มีเซอร์วิสชื่อ "${n}" อยู่แล้ว` };
      checkColumns(columns);
      const used = d.services.map((s) => s.color);
      const s: Service = { id: `s-${Math.random().toString(16).slice(2, 14)}`, name: n, color: color ?? SERVICE_COLORS.find((c) => !used.includes(c)) ?? SERVICE_COLORS[0], columns: columns.map((c) => c.trim()), taxonomyVersion: 1, sort: d.services.length };
      d.services.push(s);
      return clone(s);
    },
    updateService: async (projectId, id, patch) => {
      const d = lazy(projectId);
      const s = d.services.find((x) => x.id === id);
      if (!s) throw { code: "not_found", message: "ไม่พบเซอร์วิส" };
      if (patch.name != null) {
        const n = patch.name.split(/\s+/).filter(Boolean).join(" ");
        if (!n) throw { code: "invalid_name", message: "ชื่อเซอร์วิสต้องยาว 1–60 ตัวอักษร" };
        if (d.services.some((x) => x.id !== id && x.name.toLowerCase() === n.toLowerCase())) throw { code: "duplicate_name", message: `มีเซอร์วิสชื่อ "${n}" อยู่แล้ว` };
        d.tickets.forEach((t) => { if (t.service === s.name) t.service = n; });
        s.name = n;
      }
      if (patch.color != null) s.color = patch.color;
      return clone(s);
    },
    deleteService: async (projectId, id) => {
      const d = lazy(projectId);
      d.services = d.services.filter((s) => s.id !== id);
      d.taxonomy = d.taxonomy.filter((t) => t.serviceId !== id);
    },
    setServiceColumns: async (projectId, id, specs) => {
      const d = lazy(projectId);
      const s = d.services.find((x) => x.id === id);
      if (!s) throw { code: "not_found", message: "ไม่พบเซอร์วิส" };
      const names = specs.map((c) => c.name.trim());
      checkColumns(names);
      const remap = (v: Record<string, string>) => Object.fromEntries(specs.map((c, i) => [names[i], c.from ? v[c.from] ?? "" : ""]));
      d.taxonomy.filter((t) => t.serviceId === id).forEach((t) => { t.values = remap(t.values); });
      d.tickets.filter((t) => t.service === s.name).forEach((t) => { t.fields = remap(t.fields); if (t.aiFields) t.aiFields = remap(t.aiFields); });
      s.columns = names;
      s.taxonomyVersion++;
      return clone(s);
    },
    saveTaxonomyRow: async (projectId, serviceId, row) => {
      const d = lazy(projectId);
      const s = d.services.find((x) => x.id === serviceId);
      if (!s) throw { code: "not_found", message: "ไม่พบเซอร์วิส" };
      const values: Record<string, string> = {};
      for (const c of s.columns) {
        const v = (row.values[c] ?? "").trim();
        if (!v) throw { code: "invalid_row", message: `ช่อง "${c}" ว่าง` };
        values[c] = v;
      }
      const same = (a: Record<string, string>) => s.columns.every((c) => (a[c] ?? "") === values[c]);
      const rows = d.taxonomy.filter((t) => t.serviceId === serviceId);
      if (rows.some((t) => t.id !== row.id && same(t.values))) throw { code: "duplicate_row", message: "มีหมวดนี้อยู่แล้ว" };
      let t = row.id ? d.taxonomy.find((x) => x.id === row.id) : undefined;
      if (t) {
        const old = t.values;
        d.tickets.filter((x) => x.service === s.name && s.columns.every((c) => x.fields[c] === old[c])).forEach((x) => { x.fields = { ...values }; });
        Object.assign(t, { values, description: row.description.trim(), examples: row.examples.trim(), cause: row.cause ?? null });
      } else {
        t = { id: `t-${Math.random().toString(16).slice(2, 14)}`, serviceId, code: "", values, description: row.description.trim(), examples: row.examples.trim(), cause: row.cause ?? null };
        d.taxonomy.push(t);
      }
      s.taxonomyVersion++;
      return clone(recode(d.taxonomy.filter((x) => x.serviceId === serviceId)).find((x) => x.id === t!.id)!);
    },
    taxonomyRowUsage: async (projectId, rowId) => {
      const d = lazy(projectId);
      const t = d.taxonomy.find((x) => x.id === rowId);
      const s = d.services.find((x) => x.id === t?.serviceId);
      if (!t || !s) return 0;
      return d.tickets.filter((x) => x.service === s.name && s.columns.every((c) => x.fields[c] === t.values[c])).length;
    },
    deleteTaxonomyRow: async (projectId, rowId, moveTo) => {
      const d = lazy(projectId);
      const t = d.taxonomy.find((x) => x.id === rowId);
      const s = d.services.find((x) => x.id === t?.serviceId);
      if (!t || !s) throw { code: "not_found", message: "ไม่พบหมวดนี้" };
      const target = moveTo ? d.taxonomy.find((x) => x.id === moveTo) : null;
      const hit = d.tickets.filter((x) => x.service === s.name && s.columns.every((c) => x.fields[c] === t.values[c]));
      hit.forEach((x) => {
        if (target) { x.fields = { ...target.values }; x.source = "human"; } else { x.fields = {}; x.source = "error"; x.confidence = null; }
      });
      d.taxonomy = d.taxonomy.filter((x) => x.id !== rowId);
      s.taxonomyVersion++;
      return hit.length;
    },
    previewTaxonomyImport: async (projectId, path, _service, roles) => {
      await wait(300);
      const d = lazy(projectId);
      const fileName = path.split(/[\\/]/).pop() ?? path;
      const mk = (name: string, rows: [string, string, string][]) => ({
        name, exists: d.services.some((s) => s.name === name), existingRows: d.taxonomy.filter((t) => d.services.find((s) => s.name === name)?.id === t.serviceId).length,
        columns: [...COLS], rows: rows.map(([a, b, desc]) => ({ id: null, values: { [COLS[0]]: a, [COLS[1]]: b }, description: desc, examples: "" })), errors: [] as { row: number; message: string }[], warnings: [] as { row: number; message: string }[],
      });
      const smart = mk("Smart Home", [["อุปกรณ์", "กล้องออฟไลน์", "กล้องวงจรปิดขึ้นออฟไลน์"], ["อุปกรณ์", "เซ็นเซอร์ไม่ทำงาน", ""], ["แอปพลิเคชัน", "แจ้งเตือนไม่เด้ง", "ไม่ได้รับการแจ้งเตือนในแอป"]]);
      smart.warnings.push({ row: 4, message: "อุปกรณ์ › เซ็นเซอร์ไม่ทำงาน ไม่มีคำอธิบาย · AI อาจจัดได้แม่นน้อยลง" });
      smart.errors.push({ row: 6, message: "ช่อง \"หัวข้อย่อย\" ว่าง — ไม่นำเข้าแถวนี้" });
      const mobile = mk("Mobile", TAXONOMY.Mobile.map(([a, b, c]) => [a, b, c] as [string, string, string]));
      const headers = ["No", "เซอร์วิส", COLS[0], COLS[1], "คำอธิบาย", "Classification", "Jan"];
      const guessed = ["ignore", "service", "level", "level", "description", "cause", "ignore"] as const;
      return { fileName, headers, roles: (roles && roles.length === headers.length ? roles : [...guessed]) as typeof guessed[number][], services: [mobile, smart] };
    },
    applyTaxonomyImport: async (projectId, path, service) => {
      const prev = await backend.previewTaxonomyImport(projectId, path, service);
      const d = lazy(projectId);
      const out: Service[] = [];
      for (const sp of prev.services) {
        let s = d.services.find((x) => x.name === sp.name);
        if (!s) s = await backend.createService(projectId, sp.name, sp.columns);
        const svc = d.services.find((x) => x.id === s!.id)!;
        d.taxonomy = d.taxonomy.filter((t) => t.serviceId !== svc.id);
        sp.rows.forEach((r, i) => d.taxonomy.push({ id: `t-${svc.id}-${i}-${Date.now()}`, serviceId: svc.id, code: "", values: r.values, description: r.description, examples: r.examples, cause: r.cause ?? null }));
        svc.columns = [...sp.columns];
        svc.taxonomyVersion++;
        out.push(clone(svc));
      }
      return out;
    },
    saveTaxonomyTemplate: async () => { await wait(200); },

    previewImport: async (projectId, path, sheet): Promise<ImportPreview> => {
      lazy(projectId);
      await wait(250);
      const pattern = patterns.find((p) => p.projectId === projectId);
      return {
        fileName: path.split(/[\\/]/).pop() ?? path, sheet: sheet ?? "ต.ค.", sheets: ["ต.ค.", "สรุป"], headers: [...PREVIEW_HEADERS],
        rows: clone(PREVIEW_ROWS), rowCount: 4812, pattern: pattern ? { id: pattern.id, name: pattern.name } : null,
        roles: [...PREVIEW_ROLES], dateOrder: pattern ? "dmy" : null,
      };
    },
    importAnalyze: async (projectId, _path, _sheet, roles, dateOrder) => {
      await wait(120);
      const need = ["ticket", "date", "service"].every((r) => roles.filter((x) => x === r).length === 1) && roles.includes("problem");
      if (!need) throw { code: "invalid_roles", message: "เลือกคอลัมน์ให้ครบทั้งสี่บทบาทก่อน (เลขทิกเก็ต วันที่ เซอร์วิส อย่างละ 1 และปัญหาอย่างน้อย 1)" };
      const known = new Set(lazy(projectId).services.map((s) => s.name));
      const svcIdx = roles.indexOf("service");
      const counts: Record<string, number> = {};
      PREVIEW_ROWS.forEach((r) => { counts[r[svcIdx]] = (counts[r[svcIdx]] ?? 0) + 1; });
      const services = Object.entries(counts).map(([name, n]) => ({ name, known: known.has(name), count: Math.round((n / PREVIEW_ROWS.length) * 4760) }));
      services.push({ name: "Smart Home", known: false, count: 12 });
      const sample = PREVIEW_HEADERS.map((h, i) => (roles[i] === "problem" ? `${h}: ${PREVIEW_ROWS[0][i]}` : null)).filter(Boolean).join(", ");
      return {
        dateFrom: "2026-10-01", dateTo: "2026-10-31", months: ["2026-10"], duplicates: 37, invalid: 2,
        invalidRows: [{ row: 214, message: "ไม่มีเลขทิกเก็ต" }, { row: 3881, message: "อ่านวันที่ไม่ได้: ไม่ระบุ" }],
        services, sample, dateOrder: dateOrder ?? "dmy", dateAmbiguous: false, newRows: 4773,
      };
    },
    importCommit: async (projectId, path, _sheet, roles, _order, _replace, patternName) => {
      await wait(500);
      if (patternName) {
        const ex = patterns.find((p) => p.projectId === projectId);
        const roleMap = { ticket: PREVIEW_HEADERS[roles.indexOf("ticket")] ?? null, date: PREVIEW_HEADERS[roles.indexOf("date")] ?? null, service: PREVIEW_HEADERS[roles.indexOf("service")] ?? null, problem: PREVIEW_HEADERS.filter((_, i) => roles[i] === "problem") };
        if (ex) Object.assign(ex, { name: patternName, roles: roleMap });
        else patterns.push({ projectId, id: `rp-${patterns.length + 1}`, name: patternName, headers: [...PREVIEW_HEADERS], roles: roleMap, dateFormat: "dmy" });
      }
      lastImportFile[projectId] = path.split(/[\\/]/).pop() ?? path;
      return { importId: "im-mock", rowsTotal: 4812, rowsNew: 4773, rowsDuplicate: 37, rowsInvalid: 2, unknownService: 12 };
    },
    listPatterns: async (projectId) => clone(patterns.filter((p) => p.projectId === projectId).map(({ projectId: _p, ...rest }) => rest)),
    updatePattern: async (_projectId, id, patch) => {
      const p = patterns.find((x) => x.id === id);
      if (!p) throw { code: "not_found", message: "ไม่พบรูปแบบรีพอร์ต" };
      if (patch.name) p.name = patch.name.trim();
      if (patch.roles) {
        const r = patch.roles;
        p.roles = { ticket: p.headers[r.indexOf("ticket")] ?? null, date: p.headers[r.indexOf("date")] ?? null, service: p.headers[r.indexOf("service")] ?? null, problem: p.headers.filter((_, i) => r[i] === "problem") };
      }
      const { projectId: _p, ...rest } = p;
      return clone(rest);
    },
    deletePattern: async (_projectId, id) => { patterns = patterns.filter((p) => p.id !== id); },

    startClassify: async (projectId) => {
      if (jobs[projectId]?.status === "running" || jobs[projectId]?.status === "paused") throw { code: "job_running", message: "มีงานจัดหมวดของโปรเจกต์นี้อยู่แล้ว — หยุดหรือรอให้เสร็จก่อน" };
      startJob(projectId, lastImportFile[projectId] ?? "incident_report_oct2026.xlsx", null, true);
      return clone(jobs[projectId]);
    },
    classifyStatus: async (projectId) => (jobs[projectId] ? clone(jobs[projectId]) : null),
    pauseClassify: async (projectId) => { const j = jobs[projectId]; if (j) { j.status = "paused"; emit("classify://progress", clone(j)); } },
    resumeClassify: async (projectId) => {
      const j = jobs[projectId];
      if (!j) throw { code: "not_found", message: "ไม่มีงานค้าง" };
      j.status = "running";
      j.message = null;
      emit("classify://progress", clone(j));
      return clone(j);
    },
    cancelClassify: async (projectId) => { const j = jobs[projectId]; if (j) { j.status = "cancelled"; emit("classify://progress", clone(j)); } },
    reclassify: async (projectId, ticketIds, lowOnly) => {
      const d = lazy(projectId);
      const n = ticketIds ? ticketIds.length : d.tickets.filter((t) => t.source !== "human" && (t.source === "error" || (t.confidence ?? 1) < lowThreshold(projectId))).length;
      startJob(projectId, "จัดใหม่", null, true);
      jobs[projectId].total = n || (lowOnly ? 0 : 1);
      return clone(jobs[projectId]);
    },
    classifyTrial: async (projectId) => {
      await wait(1500);
      const d = lazy(projectId);
      const pick = d.services.flatMap((s) => d.tickets.filter((t) => t.service === s.name).slice(0, 5));
      return {
        items: pick.slice(0, 20).map((t, i) => ({
          ticketNo: t.ticketNo, service: t.service, text: t.problemText, category: i % 9 === 4 ? null : Object.values(t.fields).join(" › ") || null,
          confidence: i % 9 === 4 ? 0.3 : t.confidence ?? 0.8, reason: i % 9 === 4 ? "ไม่ตรงหมวดใดชัดเจน" : t.reason, cause: i % 9 === 4 ? "unclear" : t.cause ?? "unclear",
          extra: decideExtra(causeCfg[projectId], t), low: i % 9 === 4 || (t.confidence ?? 1) < 0.7, error: null,
        })),
        tokensIn: 8200, tokensOut: 940, cost: 0.019, elapsedMs: 1480,
      };
    },
    getPref: async (projectId, key) => prefs[`${projectId}:${key}`] ?? null,
    setPref: async (projectId, key, value) => { prefs[`${projectId}:${key}`] = value; },

    // same semantics as results.rs (search, filters, per-column contains, sort, paging)
    queryResults: async (projectId, q) => {
      await wait(60);
      const thr = lowThreshold(projectId);
      const isLow = (t: TicketRow) => !["human", "error", "unknown_service"].includes(t.source) && (t.confidence ?? 0) < thr;
      const val = (t: TicketRow, key: string): string | number | null => {
        if (key === "ticketNo") return t.ticketNo;
        if (key === "date") return t.date;
        if (key === "service") return t.service;
        if (key === "problem") return t.problemText;
        if (key === "confidence") return t.confidence;
        if (key === "source") return t.source;
        if (key === "cause") return t.cause ?? null;
        if (key.startsWith("cat:")) return t.fields[key.slice(4)] ?? null;
        if (key.startsWith("src:")) return t.sourceRow[key.slice(4)] ?? null;
        if (key.startsWith("ext:")) return t.extra?.[key.slice(4)] ?? null;
        return null;
      };
      const s = (q.search ?? "").trim().toLowerCase();
      let all = lazy(projectId).tickets.filter((t) =>
        (!q.service || t.service === q.service) &&
        (!q.month || t.month === q.month) &&
        (!q.category || t.fields[COLS[0]] === q.category) &&
        (!q.lowOnly || isLow(t)) &&
        (!q.errorOnly || t.source === "error") &&
        (!q.cause || (q.cause === "none" ? !t.cause : t.cause === q.cause)) &&
        (!s || t.ticketNo.toLowerCase().includes(s) || t.problemText.toLowerCase().includes(s)) &&
        (q.filters ?? []).every((f) => !f.value.trim() || String(val(t, f.key) ?? "").toLowerCase().includes(f.value.trim().toLowerCase())),
      );
      if (q.sort) {
        const dir = q.desc ? -1 : 1;
        all = [...all].sort((a, b) => {
          const x = val(a, q.sort!), y = val(b, q.sort!);
          if (x == null) return 1;
          if (y == null) return -1;
          return (x < y ? -1 : x > y ? 1 : 0) * dir;
        });
      }
      const lowCount = lazy(projectId).tickets.filter(isLow).length;
      return { total: all.length, lowCount, rows: clone(all.slice(q.offset, q.offset + q.limit)) };
    },
    sourceColumns: async () => [...PREVIEW_HEADERS, "Solution"],
    setCategory: async (projectId, ids, fields) => {
      await wait(80);
      const d = lazy(projectId);
      const rows = d.tickets.filter((t) => ids.includes(t.id));
      if (new Set(rows.map((r) => r.service)).size > 1) throw { code: "mixed_services", message: "แก้หลายแถวพร้อมกันได้เฉพาะทิกเก็ตของเซอร์วิสเดียวกัน" };
      const svc = d.services.find((s) => s.name === rows[0]?.service);
      const ok = svc && d.taxonomy.some((t) => t.serviceId === svc.id && svc.columns.every((c) => t.values[c] === fields[c]));
      if (!ok) throw { code: "invalid_category", message: "หมวดนี้ไม่อยู่ในตารางหมวดหมู่ของเซอร์วิส" };
      rows.forEach((r) => { r.fields = { ...fields }; r.source = "human"; r.editedBy = settings.userName; });
      return rows.length;
    },
    setCause: async (projectId, ids, cause) => {
      await wait(60);
      if (!["user", "program", "unclear"].includes(cause)) throw { code: "invalid_cause", message: "ต้นเหตุต้องเป็น ผู้ใช้ โปรแกรม หรือ ไม่ชัดเจน" };
      const rows = lazy(projectId).tickets.filter((t) => ids.includes(t.id) && !["error", "unknown_service", "pending"].includes(t.source));
      if (!rows.length) throw { code: "not_classified", message: "ทิกเก็ตนี้ยังไม่ได้จัดหมวด — จัดหมวดก่อนแล้วค่อยแก้ต้นเหตุ" };
      rows.forEach((r) => { r.aiCause ??= r.cause ?? null; r.cause = cause; r.editedBy = settings.userName; });
      return rows.length;
    },
    projectMonths: async (projectId) => [...new Set(lazy(projectId).tickets.map((t) => t.month))].sort(),
    // the same engine the offline HTML report uses (lib/pivotjs.ts)
    pivot: async (projectId, cfg) => { await wait(40); return pivotJs(lazy(projectId).tickets, cfg); },
    drill: async (projectId, cfg, cell: DrillCell, limit) => {
      await wait(40);
      const rows = drillJs(lazy(projectId).tickets, cfg, cell.path, cell.col);
      return { total: rows.length, rows: clone(rows.slice(0, limit)) };
    },
    pivotCharts: async (projectId, from, to, filters) => chartsJs(lazy(projectId).tickets, { from, to, filters }, lazy(projectId).services),
    pivotValues: async (projectId, field, from, to) => fieldValuesJs(lazy(projectId).tickets, field, from, to),
    savedViews: async (projectId) => clone(views[projectId] ?? (views[projectId] = defaultViews())),
    saveView: async (projectId, id, name, config) => {
      const list = (views[projectId] ??= defaultViews());
      const v = list.find((x) => x.id === id);
      if (v) Object.assign(v, { name, config });
      else list.push({ id: `v-${Date.now()}`, name, config });
      return clone(v ?? list[list.length - 1]);
    },
    deleteView: async (projectId, id) => { views[projectId] = (views[projectId] ?? []).filter((v) => v.id !== id); },
    exportConfig: async (ids) => { await wait(300); return ids ? ids.length : projects.length; },
    configDiff: async () => {
      await wait(300);
      return [
        { name: "Call Center A", newProject: false, servicesAdded: 1, servicesChanged: 0, categoriesAdded: 4, categoriesChanged: 2, categoriesRemoved: 1, ticketsAffected: 37, patternsAdded: 0, patternsChanged: 1, viewsAdded: 1, viewsChanged: 0 },
        { name: "NOC Incident", newProject: false, servicesAdded: 0, servicesChanged: 0, categoriesAdded: 0, categoriesChanged: 0, categoriesRemoved: 0, ticketsAffected: 0, patternsAdded: 0, patternsChanged: 0, viewsAdded: 0, viewsChanged: 0 },
        { name: "Call Center C", newProject: true, servicesAdded: 2, servicesChanged: 0, categoriesAdded: 12, categoriesChanged: 0, categoriesRemoved: 0, ticketsAffected: 0, patternsAdded: 1, patternsChanged: 0, viewsAdded: 2, viewsChanged: 0 },
      ];
    },
    configApply: async (path) => { const d = await backend.configDiff(path); if (!projects.some((p) => p.name === "Call Center C")) await backend.createProject("Call Center C"); return d; },
    exportDefaultName: async (projectId, scope, ext) => `${projects.find((p) => p.id === projectId)?.name ?? "project"}_${scope.from}_${scope.to}.${ext}`,
    exportCsv: async (projectId, scope) => { await wait(400); return lazy(projectId).tickets.filter((t) => t.month >= scope.from && t.month <= scope.to && (!scope.service || t.service === scope.service)).length; },
    exportIncask: async (projectId, scope) => {
      await wait(600);
      const p = projects.find((x) => x.id === projectId)!;
      const n = lazy(projectId).tickets.filter((t) => t.month >= scope.from && t.month <= scope.to && (!scope.service || t.service === scope.service)).length;
      return { format: "incask", version: 1, exportedAt: new Date().toISOString(), appVersion: __APP_VERSION__, from: scope.from, to: scope.to, service: scope.service, projectName: p.name, projectColor: p.color, schemaVersion: 1, tickets: n };
    },
    exportHtml: async () => { await wait(700); return 512_000; },
    listInsights: async (projectId, from, to) => clone(insights.filter((i) => i.projectId === projectId && i.from === from && i.to === to).map(({ projectId: _p, ...i }) => i)),
    getCauseConfig: async (projectId) => clone(causeCfg[projectId] ?? { instructions: "", contextCols: [], rules: [], categoryFirst: true, fields: [] }),
    extraColumns: async (projectId) => {
      const names = new Set<string>((causeCfg[projectId]?.fields ?? []).map((f) => f.name));
      for (const t of lazy(projectId).tickets) Object.keys(t.extra ?? {}).forEach((k) => names.add(k));
      return [...names];
    },
    setExtra: async (projectId, ids, name, value) => {
      await wait(60);
      if (!lazy(projectId).tickets.some((t) => t.extra && name in t.extra)) throw { code: "invalid_field", message: `ไม่มีคอลัมน์ "${name}" ในตั้งค่าโปรเจกต์` };
      const rows = lazy(projectId).tickets.filter((t) => ids.includes(t.id) && !["error", "unknown_service", "pending"].includes(t.source));
      if (!rows.length) throw { code: "not_classified", message: "ทิกเก็ตนี้ยังไม่ได้จัดหมวด — จัดหมวดก่อนแล้วค่อยแก้" };
      const v = value.trim();
      rows.forEach((t) => {
        const human = { ...(t.humanExtra ?? {}) };
        if (v) human[name] = v; else delete human[name];
        t.humanExtra = human;
        t.extra = { ...decideExtra(causeCfg[projectId], t), ...human };
        t.extraEdited = Object.keys(human);
      });
      return rows.length;
    },
    saveCauseConfig: async (projectId, config) => {
      await wait(120);
      config.rules.forEach((r, i) => {
        if (!r.col) throw { code: "invalid_rule", message: `กฎข้อ ${i + 1}: เลือกคอลัมน์ก่อน` };
        if (r.op !== "empty" && !r.value.trim()) throw { code: "invalid_rule", message: `กฎข้อ ${i + 1}: ใส่ค่าที่จะเทียบ` };
      });
      const names = new Set<string>();
      config.fields = config.fields.map((f) => ({ ...f, name: f.name.trim().replace(/\s+/g, " "), instruction: f.instruction.trim(), default: f.default.trim() }));
      for (const f of config.fields) {
        if (!f.name) throw { code: "invalid_field", message: "ตั้งชื่อคอลัมน์เพิ่มเติมก่อน" };
        if (names.has(f.name.toLowerCase())) throw { code: "invalid_field", message: `ชื่อคอลัมน์ "${f.name}" ซ้ำหรือยาวเกิน 60 ตัวอักษร` };
        names.add(f.name.toLowerCase());
        if (f.ai && !f.instruction) throw { code: "invalid_field", message: `คอลัมน์ "${f.name}": บอก AI ว่าต้องใส่อะไร` };
        f.rules.forEach((r, i) => {
          if (!r.col) throw { code: "invalid_rule", message: `คอลัมน์ "${f.name}" กฎข้อ ${i + 1}: เลือกคอลัมน์ก่อน` };
          if (r.op !== "empty" && !r.value.trim()) throw { code: "invalid_rule", message: `คอลัมน์ "${f.name}" กฎข้อ ${i + 1}: ใส่ค่าที่จะเทียบ` };
        });
      }
      causeCfg[projectId] = { ...clone(config), instructions: config.instructions.trim() };
      return clone(causeCfg[projectId]);
    },
    applyCauseRules: async (projectId, dryRun) => {
      await wait(150);
      const cfg = causeCfg[projectId];
      const d = lazy(projectId);
      const res = { changed: 0, byRule: (cfg?.rules ?? []).map(() => 0), skippedHuman: 0, extraChanged: 0, byField: (cfg?.fields ?? []).map(() => 0) };
      for (const t of d.tickets) {
        if (["error", "unknown_service", "pending"].includes(t.source)) continue;
        (cfg?.fields ?? []).forEach((f, j) => { if (f.rules.some((r) => condMatches(r, t))) res.byField[j]++; });
        const extra = { ...decideExtra(cfg, t), ...(t.humanExtra ?? {}) };
        if (JSON.stringify(extra) !== JSON.stringify(t.extra ?? {})) { res.extraChanged++; if (!dryRun) t.extra = extra; }
        const i = (cfg?.rules ?? []).findIndex((r) => condMatches(r, t));
        if (i >= 0) res.byRule[i]++;
        if (t.editedBy) { res.skippedHuman++; continue; }
        const next = i >= 0 ? cfg!.rules[i].cause : t.aiCause ?? t.cause ?? null;
        if (next !== (t.cause ?? null)) { res.changed++; if (!dryRun) { t.aiCause ??= t.cause ?? null; t.cause = next; } }
      }
      return res;
    },
    insightCategories: async (projectId, from, to) => {
      const d = lazy(projectId);
      const m = new Map<string, { service: string; values: Record<string, string>; label: string; cause: string | null; count: number }>();
      d.tickets.filter((t) => t.month >= from && t.month <= to && Object.keys(t.fields).length).forEach((t) => {
        const k = t.service + JSON.stringify(t.fields);
        const svc = d.services.find((s) => s.name === t.service);
        const row = d.taxonomy.find((r) => r.serviceId === svc?.id && svc!.columns.every((c) => r.values[c] === t.fields[c]));
        const g = m.get(k) ?? { service: t.service, values: t.fields, label: (svc?.columns ?? []).map((c) => t.fields[c]).join(" › "), cause: row?.cause ?? null, count: 0 };
        g.count++;
        m.set(k, g);
      });
      return [...m.values()].sort((a, b) => b.count - a.count);
    },
    analyzeCategories: async (projectId, scope, only, missingOnly) => {
      const d = lazy(projectId);
      const rows = d.tickets.filter((t) => t.month >= scope.from && t.month <= scope.to && Object.keys(t.fields).length);
      const groups = new Map<string, { service: string; values: Record<string, string>; n: number }>();
      rows.forEach((t) => { const k = t.service + JSON.stringify(t.fields); const g = groups.get(k) ?? { service: t.service, values: t.fields, n: 0 }; g.n++; groups.set(k, g); });
      let todo = [...groups.values()];
      if (only) todo = todo.filter((g) => only.some((o) => o.service === g.service && JSON.stringify(o.values) === JSON.stringify(g.values)));
      const has = (g: { service: string; values: Record<string, string> }) => insights.some((i) => i.projectId === projectId && i.service === g.service && JSON.stringify(i.values) === JSON.stringify(g.values) && i.from === scope.from && i.to === scope.to);
      if (missingOnly) todo = todo.filter((g) => !has(g));
      let done = 0;
      for (const g of todo) {
        await wait(gatewayDown ? 50 : 120);
        if (gatewayDown) return { done, failed: todo.length - done, tokensIn: 0, tokensOut: 0, cost: null, errors: ["ต่อ Gateway ไม่ได้ — ตรวจ VPN แล้วลองใหม่", `หยุด — ยังไม่ได้วิเคราะห์อีก ${todo.length - done} หมวด`] };
        const label = Object.values(g.values).join(" › ");
        const i = insights.findIndex((x) => x.projectId === projectId && x.service === g.service && JSON.stringify(x.values) === JSON.stringify(g.values) && x.from === scope.from && x.to === scope.to);
        const item = {
          projectId, service: g.service, values: g.values, label, from: scope.from, to: scope.to, tickets: g.n, model: settings.model, createdAt: new Date().toISOString(),
          analysis: {
            summary: `${label} เกิด ${g.n} เคสในช่วงนี้ ส่วนใหญ่ลูกค้าแจ้งซ้ำหลังลองแก้เองไม่สำเร็จ และเพิ่มขึ้นช่วงปลายเดือน`,
            symptoms: "- ใช้งานได้เป็นช่วงแล้วหลุด\n- เกิดซ้ำหลังรีสตาร์ท\n- แจ้งเข้ามามากช่วงเย็น",
            rootCause: "- อุปกรณ์ฝั่งลูกค้าตั้งค่าไม่ถูกต้อง\n- ระบบปลายทางตอบช้าในช่วงโหลดสูง",
            resolution: "- แนะนำรีสตาร์ทและล้างแคช\n- เปิด Incident ให้ทีมระบบตรวจสอบเมื่อพบหลายสาขา",
            prevention: "- ทำคู่มือแก้ปัญหาเบื้องต้นให้สาขา\n- ตั้งการแจ้งเตือนเมื่อจำนวนเคสต่อวันเกินปกติ",
          },
        };
        if (i >= 0) insights[i] = item; else insights.push(item);
        done++;
        emit("insight://progress", { projectId, done, total: todo.length });
      }
      return { done, failed: 0, tokensIn: done * 9200, tokensOut: done * 410, cost: done * 0.012, errors: [] };
    },
    exportAnalysis: async (projectId, scope) => { await wait(500); return lazy(projectId).tickets.filter((t) => t.month >= scope.from && t.month <= scope.to && (!scope.service || t.service === scope.service)).length; },
    revealFile: async () => {},
    inspectIncask: async (_path, projectId) => {
      await wait(300);
      const manifest = { format: "incask", version: 1, exportedAt: "2026-11-20T09:00:00Z", appVersion: "0.1.0", from: "2026-08", to: "2026-10", service: null, projectName: "Call Center A", projectColor: "#217346", schemaVersion: 1, tickets: 1740 };
      return { manifest, tickets: 1740, months: ["2026-08", "2026-09", "2026-10"], services: ["Internet", "IPTV", "Mobile", "Fixed Line"], conflicts: projectId === "cc-a" ? 1740 : projectId ? 0 : 0 };
    },
    importIncask: async (_path, name) => {
      await wait(400);
      let n = (name ?? "Call Center A").trim();
      const base = n;
      for (let i = 1; projects.some((p) => p.name.toLowerCase() === n.toLowerCase()); i++) n = i === 1 ? `${base} (นำเข้า)` : `${base} (นำเข้า ${i})`;
      const p: Project = { id: `p-${Math.random().toString(16).slice(2, 14)}`, name: n, color: "#217346", sort: projects.length };
      projects.push(p);
      PROJECT_DEFS[p.id] = { scale: 1, seed: 17, services: ["Internet", "IPTV", "Mobile", "Fixed Line"] };
      return clone(p);
    },
    mergeIncask: async (projectId, _path, takeTheirs) => { await wait(500); const c = projectId === "cc-a" ? 1740 : 0; return { added: 1740 - c, replaced: takeTheirs ? c : 0, kept: takeTheirs ? 0 : c, servicesAdded: 0 }; },
    pendingOpenFile: async () => null,
    fileSession: async () => (fileSession ? clone(fileSession) : null),
    fileNew: async () => {
      await wait(80);
      model.clear();
      fileSession = {
        path: null,
        name: "ไม่มีชื่อ.incask",
        dirty: true,
        readOnly: false,
        lockedBy: null,
        tableCount: 0,
      };
      return sessionDto();
    },
    fileOpen: async (path) => {
      await wait(120);
      const name = path.split(/[/\\]/).pop() || "file.incask";
      const readOnly = path.toLowerCase().includes("readonly");
      const low = name.toLowerCase();
      model.seed(low.includes("noc") ? "noc" : low.includes("branch") ? "branch" : "callcenter");
      fileSession = {
        path,
        name,
        dirty: false,
        readOnly,
        lockedBy: readOnly ? { user: "Suda", machine: "NB-SUDA", pid: 4242, heartbeatAt: Date.now() } : null,
        tableCount: model.count(),
      };
      if (!readOnly) touchRecent(path, name, fileSession.tableCount);
      return sessionDto();
    },
    fileSave: async () => {
      await wait(100);
      if (!fileSession) throw { code: "no_session", message: "ยังไม่ได้เปิดไฟล์" };
      if (fileSession.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว บันทึกไม่ได้" };
      if (!fileSession.path) throw { code: "need_path", message: "ยังไม่มีที่เก็บไฟล์ — ใช้บันทึกเป็น…" };
      const savedPath = fileSession.path;
      fileSession = { ...fileSession, dirty: false };
      touchRecent(savedPath, fileSession.name, fileSession.tableCount);
      recoverable = recoverable.filter((r) => r.path !== savedPath);
      return sessionDto();
    },
    fileSaveAs: async (path) => {
      await wait(120);
      if (!fileSession) throw { code: "no_session", message: "ยังไม่ได้เปิดไฟล์" };
      if (fileSession.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว บันทึกไม่ได้" };
      const name = path.split(/[/\\]/).pop() || "file.incask";
      fileSession = { ...fileSession, path, name, dirty: false, readOnly: false, lockedBy: null };
      touchRecent(path, name, fileSession.tableCount);
      return sessionDto();
    },
    fileClose: async () => {
      await wait(40);
      model.clear();
      fileSession = null;
    },
    fileMarkDirty: async () => {
      if (!fileSession) throw { code: "no_session", message: "ยังไม่ได้เปิดไฟล์" };
      if (fileSession.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      fileSession = { ...fileSession, dirty: true };
      return sessionDto();
    },
    listRecentFiles: async () => clone(settings.recentFiles),
    removeRecentFile: async (path) => {
      settings.recentFiles = settings.recentFiles.filter((r) => r.path.toLowerCase() !== path.toLowerCase());
      return clone(settings.recentFiles);
    },
    listRecoverable: async () => clone(recoverable),
    recoverFile: async (id) => {
      const rec = recoverable.find((r) => r.id === id);
      if (!rec) throw { code: "not_found", message: "ไม่พบสำเนากู้คืน" };
      recoverable = recoverable.filter((r) => r.id !== id);
      model.seed("callcenter");
      fileSession = {
        path: rec.path,
        name: rec.name,
        dirty: true,
        readOnly: false,
        lockedBy: null,
        tableCount: model.count(),
      };
      return sessionDto();
    },
    discardRecovery: async (id) => {
      recoverable = recoverable.filter((r) => r.id !== id);
    },
    getUiState: async (path) => clone(uiStates[path] ?? {}),
    setUiState: async (path, stateJson) => {
      uiStates[path] = clone(stateJson);
    },
    fileLockHeartbeat: async () => {},
    listDocTables: async () => {
      await wait(60);
      return clone(docTables.map(({ rows: _r, ...m }) => m));
    },
    describeDocTable: async (tableId) => {
      await wait(80);
      const t = docTables.find((x) => x.id === tableId);
      if (!t) throw { code: "not_found", message: "ไม่พบตาราง" };
      const { rows, ...meta } = t;
      const describe: DocTableDescribe = {
        ...meta,
        sampleRows: rows.slice(0, 5).map((r) => ({ ...r })),
      };
      return clone(describe);
    },
    importDocTable: async (path) => {
      await wait(350);
      const id = `t_imp_${Date.now().toString(36)}`;
      const name = path.split(/[/\\]/).pop()?.replace(/\.[^.]+$/, "") || "ตารางใหม่";
      const rowCount = 120 + Math.floor(Math.random() * 80);
      const cols = PREVIEW_HEADERS.slice(0, 6).map((h, i) => ({
        name: h,
        kind: (i === 1 ? "date" : "text") as import("./types").DocColumnKind,
        key: i === 0,
      }));
      const rows = genTableRows("t_incidents", Math.min(8, rowCount));
      const tbl: MockDocTable = {
        id,
        name,
        kind: "import",
        rowCount,
        box: { x: 60 + docTables.length * 40, y: 60 + docTables.length * 30, w: 240, h: 260 },
        columns: cols,
        rows,
      };
      docTables.push(tbl);
      delete tableRowCache[id];
      if (fileSession) {
        fileSession = { ...fileSession, tableCount: docTables.length, dirty: true };
      }
      const res: DocTableImportResult = { tableId: id, name, rowCount, duplicateSkipped: 3 };
      return clone(res);
    },
    listTables: async () => {
      needFile();
      await wait(40);
      return model.list();
    },
    describeTable: async (tableId) => {
      needFile();
      await wait(40);
      return model.describe(tableId);
    },
    previewTableFile: async (path, sheet) => {
      needFile();
      await wait(80);
      return model.preview(path, sheet);
    },
    importTable: async (spec) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      await wait(200);
      const batch = model.importTable(spec);
      return { ...batch, session: touchFile() };
    },
    appendRows: async (tableId, path, sheet) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      await wait(160);
      const batch = model.append(tableId, path, sheet);
      return { ...batch, session: touchFile() };
    },
    renameTable: async (tableId, name) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      const table = model.rename(tableId, name);
      return { table, session: touchFile() };
    },
    deleteTable: async (tableId) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      model.delete(tableId);
      return touchFile();
    },
    setKeyColumn: async (tableId, column) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      const table = model.setKey(tableId, column);
      return { table, session: touchFile() };
    },
    setTableBox: async (tableId, x, y, collapsed) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      const table = model.setBox(tableId, x, y, collapsed);
      return { table, session: touchFile() };
    },
    listRelationships: async () => {
      needFile();
      await wait(30);
      return model.listRels();
    },
    createRelationship: async (fromTable, fromCol, toTable, toCol) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      const relationship = model.createRel(fromTable, fromCol, toTable, toCol);
      return { relationship, session: touchFile() };
    },
    updateRelationship: async (id, cardinality, active) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      const relationship = model.updateRel(id, cardinality, active);
      return { relationship, session: touchFile() };
    },
    deleteRelationship: async (id) => {
      needFile();
      if (fileSession!.readOnly) throw { code: "readonly", message: "ไฟล์เปิดแบบดูอย่างเดียว" };
      model.deleteRel(id);
      return touchFile();
    },
    exportDocTableCsv: async (q: DocTableQuery) => {
      await wait(150);
      const t = docTables.find((x) => x.id === q.tableId);
      if (!t) throw { code: "not_found", message: "ไม่พบตาราง" };
      return allRows(q.tableId).length;
    },
    queryDocTable: async (q: DocTableQuery) => {
      await wait(70);
      const t = docTables.find((x) => x.id === q.tableId);
      if (!t) throw { code: "not_found", message: "ไม่พบตาราง" };
      let rows = allRows(q.tableId);
      const term = (q.search ?? "").trim().toLowerCase();
      if (term) {
        rows = rows.filter((r) => Object.values(r).some((v) => v.toLowerCase().includes(term)));
      }
      // "<table>.<col>" = a column of another table (mock: joined by row position)
      const joined = (name: string) => {
        const other = docTables
          .filter((x) => x.id !== t.id && name.startsWith(`${x.name}.`))
          .sort((a, b) => b.name.length - a.name.length)[0];
        if (!other) return null;
        const col = name.slice(other.name.length + 1);
        const c = other.columns.find((x) => x.name === col);
        return c ? { other, col: c } : null;
      };
      const wanted = q.columns?.length ? q.columns : t.columns.filter((c) => !c.hidden).map((c) => c.name);
      const cols: DocColumn[] = [];
      const unlinked: string[] = [];
      for (const name of wanted) {
        const own = t.columns.find((c) => c.name === name);
        if (own) cols.push(own);
        else if (joined(name)) cols.push({ ...joined(name)!.col, name, key: false });
        else unlinked.push(name);
      }
      const total = rows.length;
      const slice = rows.slice(q.offset, q.offset + q.limit).map((r, i) => {
        const row: Record<string, string> = {};
        for (const c of cols) {
          const j = joined(c.name);
          if (j) {
            const otherRows = allRows(j.other.id);
            row[c.name] = otherRows.length ? otherRows[(q.offset + i) % otherRows.length][j.col.name] ?? "" : "";
          } else row[c.name] = r[c.name] ?? "";
        }
        return row;
      });
      const page: DocTablePage = { total, columns: cols, rows: slice, unlinked };
      return clone(page);
    },
    listReportPages: async () => {
      await wait(50);
      return clone(reportPages.sort((a, b) => a.sort - b.sort));
    },
    createPage: async (name) => {
      await wait(80);
      const pg: ReportPage = {
        id: `pg-${Date.now().toString(36)}`,
        name: name.trim() || `หน้า ${reportPages.length + 1}`,
        sort: reportPages.length,
        width: 1280,
        height: 720,
      };
      reportPages.push(pg);
      return clone(pg);
    },
    listVisuals: async (pageId) => {
      await wait(50);
      return clone(reportVisuals.filter((v) => v.pageId === pageId));
    },
    createVisual: async (input: ReportVisualInput) => {
      await wait(80);
      const vis: ReportVisual = {
        id: `vis-${Date.now().toString(36)}`,
        pageId: input.pageId,
        type: input.type,
        title: input.title ?? input.type,
        x: input.x,
        y: input.y,
        w: input.w,
        h: input.h,
        fieldsJson: input.fieldsJson ?? {},
        formatJson: input.formatJson ?? {},
      };
      reportVisuals.push(vis);
      return clone(vis);
    },
    updateVisual: async (id, patch: ReportVisualPatch) => {
      await wait(60);
      const i = reportVisuals.findIndex((v) => v.id === id);
      if (i < 0) throw { code: "not_found", message: "ไม่พบวิชวล" };
      reportVisuals[i] = {
        ...reportVisuals[i],
        ...patch,
        type: patch.type ?? reportVisuals[i].type,
        fieldsJson: patch.fieldsJson ?? reportVisuals[i].fieldsJson,
        formatJson: patch.formatJson ?? reportVisuals[i].formatJson,
      };
      return clone(reportVisuals[i]);
    },
    deleteVisual: async (id) => {
      await wait(50);
      reportVisuals = reportVisuals.filter((v) => v.id !== id);
    },
    pivotQueryV2: async (query: PivotQueryV2) => {
      await wait(40);
      const rows = allRows(query.tableId);
      if (!rows.length && !docTables.some((t) => t.id === query.tableId)) {
        throw { code: "not_found", message: "ไม่พบตาราง" };
      }
      return pivotRowsLocal(rows, query);
    },
    modelChat: async (message) => {
      await wait(280);
      const low = message.toLowerCase();
      const parts: DocChatResult["parts"] = [
        { type: "text", text: "รับคำสั่งแล้ว — ผมจะใช้เครื่องมือในไฟล์เท่านั้น (mock)" },
      ];
      if (/วิเคราะห์|analysis|จัดหมวด/.test(low)) {
        parts.push({
          type: "confirm",
          confirm: {
            id: "confirm-run",
            title: "รันวิเคราะห์หมวดหมู่",
            detail: "จะประมวลผลทุกแถวในตารางอินซิเดนต์ที่ยังไม่มีผลลัพธ์ (mock)",
            estimateTokens: 842_000,
            estimateCost: 12.4,
          },
        });
      } else if (/เชื่อม|relationship|join/.test(low)) {
        parts.push({
          type: "tool",
          tool: { name: "create_relationship", args: { from: "t_incidents", to: "t_solutions", column: "เลขอินซิเดนต์" } },
        });
        parts.push({ type: "text", text: "สร้างความสัมพันธ์ 1:หลาย · จับคู่ได้ประมาณ 96% (mock)" });
      } else {
        parts.push({
          type: "tool",
          tool: { name: "describe_table", args: { table: "t_incidents" } },
        });
        parts.push({ type: "text", text: "ตารางอินซิเดนต์มี 1,284 แถว — คีย์คือเลขอินซิเดนต์ (mock)" });
      }
      return { parts, tokensIn: 420, tokensOut: 180 };
    },
    reportChat: async (message) => {
      await wait(240);
      const parts: DocChatResult["parts"] = [{ type: "text", text: "กำลังจัดวางรายงานตามคำสั่ง (mock)" }];
      if (/pivot|สรุป|ตารางไขว้/.test(message)) {
        parts.push({
          type: "tool",
          tool: { name: "create_visual", args: { type: "pivot", page: "pg-summary" } },
        });
        parts.push({ type: "text", text: "เพิ่ม Pivot อินซิเดนต์ตามเซอร์วิสบนหน้าสรุปแล้ว" });
      } else {
        parts.push({
          type: "tool",
          tool: { name: "create_visual", args: { type: "card", page: "pg-summary" } },
        });
      }
      return { parts, tokensIn: 310, tokensOut: 120 };
    },
    runAnalysis: async (_tableId, newRowsOnly) => {
      await wait(100);
      const total = newRowsOnly ? 48 : 128;
      const runId = `run-${Date.now().toString(36)}`;
      mockAnalysisCancel = false;
      let done = 0;
      const tick = (): AnalysisRunProgress => {
        done = Math.min(total, done + Math.ceil(total / 8));
        const finished = done >= total || mockAnalysisCancel;
        const prog: AnalysisRunProgress = {
          runId,
          status: mockAnalysisCancel ? "cancelled" : finished ? "done" : "running",
          done,
          total,
          message: finished ? `จัดหมวดแล้ว ${done} แถว (แคช 0) (mock)` : null,
        };
        emit("analysis://progress", prog);
        return prog;
      };
      let prog = tick();
      while (prog.status === "running") {
        await wait(120);
        prog = tick();
      }
      return { ...clone(prog), saved: false, session: null };
    },
    cancelAnalysis: async () => {
      mockAnalysisCancel = true;
    },
    analysisDraft: async (tableId, source) => {
      await wait(60);
      const src = docTables.find((t) => t.id === source) ?? docTables.find((t) => t.kind !== "analysis") ?? docTables[0];
      const tax = docTables.find((t) => t.id !== src?.id && t.kind !== "analysis" && t.columns.length <= 6);
      const draft: AnalysisDraft = {
        tableId: tableId ?? null,
        name: tableId ? docTables.find((t) => t.id === tableId)?.name ?? "ผลจัดหมวด" : `จัดหมวด ${src?.name ?? ""}`.trim(),
        instruction: "",
        def: {
          source_table: src?.id ?? "",
          text_columns: src?.columns.filter((c) => c.kind === "text").slice(0, 2).map((c) => c.name) ?? [],
          taxonomy: tax ? { table: tax.id, levels: tax.columns.slice(0, 2).map((c) => c.name), description: null, examples: null } : null,
          output_columns: tax ? [...tax.columns.map((c) => c.name), "ความมั่นใจ"] : ["หมวด"],
          carry_columns: src?.columns.filter((c) => c.key).map((c) => c.name) ?? [],
          extra_ai_columns: [],
          low_confidence: 0.7,
        },
      };
      return clone(draft);
    },
    saveAnalysis: async (input) => {
      await wait(80);
      return input.tableId ?? `an-${Date.now().toString(36)}`;
    },
    importLegacyProject: async (opts) => {
      await wait(200);
      return {
        path: opts.dest,
        importedRows: 1740,
        referenceRows: 42,
        analysisRows: 1680,
      };
    },
    pickFile: async () => "C:\\Users\\me\\Downloads\\incident_report_oct2026.xlsx",
    pickSavePath: async (name) => `C:\\Users\\me\\Downloads\\${name}`,
    on: async (event, cb) => {
      const set = listeners.get(event) ?? new Set();
      set.add(cb as Listener);
      listeners.set(event, set);
      return () => set.delete(cb as Listener);
    },
  };
  return backend;
}
