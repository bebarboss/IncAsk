// Shapes shared by the Tauri backend (src-tauri) and the mock backend.
// Field names are camelCase, matching `#[serde(rename_all = "camelCase")]` in Rust.

export interface AppError {
  code: string;
  message: string;
  status?: number;
}

export interface AppInfo {
  version: string;
  dataDir: string;
  mock: boolean;
}

export type Theme = "light" | "dark" | "system";
export type FontChoice = "looped" | "sarabun" | "plex" | "system";

/** %APPDATA%\IncAsk\app.json — never contains the key. */
export interface Settings {
  theme: Theme;
  font: FontChoice;
  userName: string;
  setupDone: boolean;
  gatewayUrl: string;
  model: string;
  concurrency: 4 | 8 | 16;
  batchSize: number;
  updateUrl: string;
  autoCheckUpdate: boolean;
  sidebarCollapsed: boolean;
  lastProjectId: string | null;
  lastTestAt: number | null;
  lastTestOk: boolean | null;
  lastTestModel: string | null;
  chatModel: string;
  recentFiles: RecentFile[];
}

export interface RecentFile {
  path: string;
  name: string;
  tableCount: number;
  modifiedAt: number;
}

export interface LockHolder {
  user: string;
  machine: string;
  pid: number;
  heartbeatAt: number;
}

export interface FileSession {
  path: string | null;
  name: string;
  dirty: boolean;
  readOnly: boolean;
  lockedBy: LockHolder | null;
  tableCount: number;
}

export interface RecoverableFile {
  id: string;
  path: string | null;
  name: string;
  tableCount: number;
  modifiedAt: number;
}

/** The frontend only learns whether a key exists and its last 4 characters. */
export interface GatewayInfo {
  groupName: string;
  url: string;
  defaultUrl: string;
  hasKey: boolean;
  keyLast4: string | null;
  model: string;
  lastTestAt: number | null;
  lastTestOk: boolean | null;
}

export interface GatewayStatus {
  state: "unknown" | "ok" | "unreachable" | "error";
  message: string | null;
  checkedAt: number;
}

export interface TestResult {
  model: string;
  ok: boolean;
  reply: string | null;
  error: string | null;
  status: number | null;
  elapsedMs: number;
  unreachable: boolean;
}

export interface KeyUsage {
  keyAlias: string | null;
  spend: number | null;
  maxBudget: number | null;
  softBudget: number | null;
  budgetDuration: string | null;
  budgetResetAt: string | null;
  expires: string | null;
  tpmLimit: number | null;
  rpmLimit: number | null;
  models: string[];
}

export interface UpdateInfo {
  available: boolean;
  currentVersion: string;
  version: string | null;
  notes: string | null;
  date: string | null;
}

export interface UpdateProgress {
  downloaded: number;
  total: number | null;
  done: boolean;
}

// ------------------------------------------------------------------ projects / taxonomy

export interface Project {
  id: string;
  name: string;
  color: string;
  sort: number;
}

export interface Service {
  id: string;
  name: string;
  color: string;
  /** user-defined category columns, in hierarchy order (e.g. หัวข้อหลัก, หัวข้อย่อย) */
  columns: string[];
  taxonomyVersion: number;
  sort: number;
}

export interface TaxonomyRow {
  id: string;
  serviceId: string;
  code: string;
  values: Record<string, string>;
  description: string;
  examples: string;
  /** ต้นเหตุ fixed for this category (user | program | unclear); null = the AI judges each ticket */
  cause?: string | null;
}

// ------------------------------------------------------------------ import

export type Role = "ticket" | "date" | "problem" | "service" | "none";

export type DateOrder = "dmy" | "mdy";

export interface ImportPreview {
  fileName: string;
  sheet: string;
  sheets: string[];
  headers: string[];
  /** first 10 rows, as text */
  rows: string[][];
  rowCount: number;
  /** matched report pattern (by header signature), or null = new pattern */
  pattern: { id: string; name: string } | null;
  roles: Role[];
  /** from the matched pattern */
  dateOrder: DateOrder | null;
}

export interface ImportSummary {
  /** ISO dates yyyy-mm-dd (ค.ศ.) */
  dateFrom: string | null;
  dateTo: string | null;
  months: string[];
  duplicates: number;
  invalid: number;
  invalidRows: { row: number; message: string }[];
  services: { name: string; known: boolean; count: number }[];
  sample: string;
  dateOrder: DateOrder;
  /** every date fits both orders — ask the user */
  dateAmbiguous: boolean;
  newRows: number;
}

export interface ImportResult {
  importId: string;
  rowsTotal: number;
  rowsNew: number;
  rowsDuplicate: number;
  rowsInvalid: number;
  unknownService: number;
}

export interface ReportPattern {
  id: string;
  name: string;
  headers: string[];
  roles: { ticket: string | null; date: string | null; service: string | null; problem: string[] };
  dateFormat: string | null;
}

// ------------------------------------------------------------------ classify

export type ClassifySource = "ai" | "cache" | "human" | "error" | "unknown_service" | "pending";
export type RunStatus = "running" | "paused" | "done" | "cancelled" | "failed";

export interface RecentItem {
  ticketNo: string;
  service: string;
  text: string;
  category: string;
  low: boolean;
  cached: boolean;
}

export interface ClassifyProgress {
  runId: string;
  projectId: string;
  fileName: string;
  patternName: string | null;
  status: RunStatus;
  total: number;
  done: number;
  ai: number;
  cached: number;
  low: number;
  error: number;
  etaSec: number | null;
  concurrency: number;
  recent: RecentItem[];
  /** why the job paused or failed (Gateway down, key rejected …) */
  message?: string | null;
  tokensIn?: number;
  tokensOut?: number;
  cost?: number | null;
}

export interface TrialItem {
  ticketNo: string;
  service: string;
  text: string;
  category: string | null;
  confidence: number | null;
  reason: string | null;
  cause?: string | null;
  /** the AI's answers for the extra columns */
  extra?: Record<string, string>;
  low: boolean;
  error: string | null;
}

export interface TrialResult {
  items: TrialItem[];
  tokensIn: number;
  tokensOut: number;
  cost: number | null;
  elapsedMs: number;
}

// ------------------------------------------------------------------ results / pivot

export interface TicketRow {
  id: string;
  ticketNo: string;
  /** yyyy-mm-dd */
  date: string;
  /** yyyy-mm */
  month: string;
  service: string;
  problemText: string;
  fields: Record<string, string>;
  aiFields: Record<string, string> | null;
  confidence: number | null;
  reason: string | null;
  source: ClassifySource;
  editedBy?: string | null;
  /** ต้นเหตุ: user | program | unclear; null = not assessed */
  cause?: string | null;
  aiCause?: string | null;
  /** every column of the source file */
  sourceRow: Record<string, string>;
  /** คอลัมน์เพิ่มเติม: name → value */
  extra?: Record<string, string>;
  /** names of extra values a person typed */
  extraEdited?: string[];
}

export interface ResultsQuery {
  search?: string;
  service?: string;
  month?: string;
  /** value of the top category column */
  category?: string;
  lowOnly?: boolean;
  errorOnly?: boolean;
  /** ต้นเหตุ: user | program | unclear | none (not assessed) */
  cause?: string;
  /** per-column contains filters; keys: ticketNo, date, service, problem, confidence, source, cat:<col>, src:<header> */
  filters?: { key: string; value: string }[];
  sort?: string | null;
  desc?: boolean;
  offset: number;
  limit: number;
}

export interface ResultsPage {
  total: number;
  lowCount: number;
  rows: TicketRow[];
}

export interface PivotConfig {
  /** 1–3 fields, outer first: service | month | source | cat:<column> | src:<file column> */
  rows: string[];
  /** across, usually "month"; "" = one total column */
  col: string;
  filters: { field: string; values: string[] }[];
  /** yyyy-mm inclusive */
  from: string;
  to: string;
}

export interface PivotNode {
  key: string;
  values: number[];
  total: number;
  children: PivotNode[];
}

export interface PivotResult {
  colKeys: string[];
  rows: PivotNode[];
  grand: number[];
  grandTotal: number;
}

export interface Charts {
  months: string[];
  trend: { name: string; color: string; values: number[] }[];
  top: { service: string; category: string; color: string; count: number }[];
}

/** what a saved view remembers */
export interface ViewConfig {
  rows: string[];
  col: string;
  value: "count" | "share";
  filters: { field: string; values: string[] }[];
  heat: boolean;
}

export interface SavedView {
  id: string;
  name: string;
  config: ViewConfig;
}

// ------------------------------------------------------------------ taxonomy editing (step 4)

export interface RowInput {
  id: string | null;
  values: Record<string, string>;
  description: string;
  examples: string;
  cause?: string | null;
}

export interface ColumnSpec {
  /** current name, or null for a new column */
  from: string | null;
  name: string;
}

export interface ImportIssue {
  row: number;
  message: string;
}

export interface ServiceImportPreview {
  name: string;
  exists: boolean;
  existingRows: number;
  columns: string[];
  rows: RowInput[];
  errors: ImportIssue[];
  warnings: ImportIssue[];
}

export type ImportColumnRole = "service" | "level" | "description" | "examples" | "cause" | "ignore";

export interface TaxonomyImportPreview {
  fileName: string;
  /** every column header in the file */
  headers: string[];
  /** what each column is used for — guessed, or as set by the user */
  roles: ImportColumnRole[];
  services: ServiceImportPreview[];
}

// ------------------------------------------------------------------ export (step 9)

export interface ExportScope {
  from: string;
  to: string;
  service: string | null;
}

export interface IncaskManifest {
  format: string;
  version: number;
  exportedAt: string;
  appVersion: string;
  from: string;
  to: string;
  service: string | null;
  projectName: string;
  projectColor: string;
  schemaVersion: number;
  tickets: number;
}

export interface IncaskInspect {
  manifest: IncaskManifest;
  tickets: number;
  months: string[];
  services: string[];
  conflicts: number;
}

export interface MergeResult {
  added: number;
  replaced: number;
  kept: number;
  servicesAdded: number;
}

// ------------------------------------------------------------------ config backup (step 10)

export interface ConfigProjectDiff {
  name: string;
  newProject: boolean;
  servicesAdded: number;
  servicesChanged: number;
  categoriesAdded: number;
  categoriesChanged: number;
  categoriesRemoved: number;
  ticketsAffected: number;
  patternsAdded: number;
  patternsChanged: number;
  viewsAdded: number;
  viewsChanged: number;
}

// ------------------------------------------------------------------ สรุปวิเคราะห์ด้วย AI

export interface InsightAnalysis {
  summary: string;
  symptoms: string;
  rootCause: string;
  resolution: string;
  prevention: string;
}

export interface Insight {
  service: string;
  values: Record<string, string>;
  label: string;
  from: string;
  to: string;
  tickets: number;
  analysis: InsightAnalysis;
  model: string;
  createdAt: string;
}

export interface InsightRun {
  done: number;
  failed: number;
  tokensIn: number;
  tokensOut: number;
  cost: number | null;
  errors: string[];
}

export interface InsightCategory {
  service: string;
  values: Record<string, string>;
  label: string;
  cause: string | null;
  count: number;
}

export interface InsightProgress {
  projectId: string;
  done: number;
  total: number;
}

// ------------------------------------------------------------------ คำสั่งถึง AI / เกณฑ์ต้นเหตุ

export interface CauseRule {
  col: string;
  op: "eq" | "contains" | "starts" | "empty";
  value: string;
  cause: string;
}

export interface CauseConfig {
  /** free text sent with the classification prompt */
  instructions: string;
  /** source columns sent with each ticket */
  contextCols: string[];
  rules: CauseRule[];
  categoryFirst: boolean;
  /** คอลัมน์เพิ่มเติม */
  fields: ExtraField[];
}

export interface FieldRule {
  col: string;
  op: CauseRule["op"];
  value: string;
  output: string;
}

export interface ExtraField {
  name: string;
  /** checked first, top to bottom */
  rules: FieldRule[];
  /** no rule matched: the AI answers following `instruction` (else `default`) */
  ai: boolean;
  instruction: string;
  default: string;
}

export interface CauseApplyResult {
  changed: number;
  byRule: number[];
  skippedHuman: number;
  extraChanged: number;
  byField: number[];
}

// ------------------------------------------------------------------ v2 document: tables / model / data

export type DocColumnKind = "text" | "number" | "date" | "bool";

export interface DocColumn {
  name: string;
  kind: DocColumnKind;
  key?: boolean;
  hidden?: boolean;
}

export interface DocTableBox {
  x: number;
  y: number;
  w: number;
  h: number;
  collapsed?: boolean;
}

export interface DocTableSummary {
  id: string;
  name: string;
  rowCount: number;
  kind: "import" | "analysis";
  box: DocTableBox;
  columns: DocColumn[];
}

export interface DocTableDescribe extends DocTableSummary {
  /** ≤ 5 sample rows for UI / chat schema */
  sampleRows: Record<string, string>[];
}

export type RelationshipCardinality = "one_to_one" | "one_to_many" | "many_to_one";

/** Spec relationship. `matchRate` is 0–1 (the canvas shows it as a percent). */
export interface DocRelationship {
  id: string;
  fromTable: string;
  fromCol: string;
  toTable: string;
  toCol: string;
  cardinality: RelationshipCardinality;
  matchRate: number | null;
  active: boolean;
}

export type ColumnType = "text" | "number" | "date" | "datetime";
export type TableKind = "imported" | "reference" | "analysis";
export type Cardinality = RelationshipCardinality;

export interface ModelColumn {
  name: string;
  displayName: string | null;
  type: ColumnType;
  dateFormat: string | null;
  sort: number;
}

export interface ModelTable {
  id: string;
  name: string;
  kind: TableKind;
  keyColumn: string | null;
  headerSignature: string | null;
  boxX: number;
  boxY: number;
  collapsed: boolean;
  sort: number;
  rowCount: number;
  /** Step 3 fills this. Step 2 returns 0 from Rust; mock may show a sample. */
  pendingRows: number;
  columns: ModelColumn[];
}

export interface TableDescription {
  table: ModelTable;
  sampleRows: string[][];
}

export interface ColumnPreview {
  name: string;
  type: ColumnType;
  samples: string[];
}

export interface TableFilePreview {
  fileName: string;
  sheets: string[];
  sheet: string;
  columns: ColumnPreview[];
  headerSignature: string;
  dataRows: number;
  matchedTableId: string | null;
  suggestedName: string;
}

export interface ImportColumnSpec {
  name: string;
  type: string;
  dateFormat?: string | null;
}

export interface ImportTableSpec {
  path: string;
  sheet: string | null;
  name: string;
  kind: "imported" | "reference";
  keyColumn: string | null;
  columns: ImportColumnSpec[];
}

export interface RowBatchResult {
  table: ModelTable;
  rowsNew: number;
  rowsDuplicate: number;
  rowsInvalid: number;
  session: FileSession;
}

export interface SavedTable {
  table: ModelTable;
  session: FileSession;
}

export type ModelRelationship = DocRelationship;

export interface SavedRelationship {
  relationship: ModelRelationship;
  session: FileSession;
}

export interface DocTableImportResult {
  tableId: string;
  name: string;
  rowCount: number;
  duplicateSkipped: number;
}

export interface DocTableQuery {
  tableId: string;
  offset: number;
  limit: number;
  search?: string;
  /** visible column names from the field panel */
  columns?: string[];
}

export interface DocTablePage {
  total: number;
  columns: DocColumn[];
  rows: Record<string, string>[];
  /** requested "<table>.<col>" with no line to the base table in the model */
  unlinked?: string[];
}

// ------------------------------------------------------------------ v2 report canvas

export type ReportVisualType = "pivot" | "table" | "bar" | "stacked_bar" | "line" | "donut" | "card" | "slicer";

export interface ReportPage {
  id: string;
  name: string;
  sort: number;
  width: number;
  height: number;
}

export interface ReportVisual {
  id: string;
  pageId: string;
  type: ReportVisualType;
  title: string;
  x: number;
  y: number;
  w: number;
  h: number;
  fieldsJson: Record<string, unknown>;
  formatJson: Record<string, unknown>;
}

export interface ReportVisualInput {
  pageId: string;
  type: ReportVisualType;
  title?: string;
  x: number;
  y: number;
  w: number;
  h: number;
  fieldsJson?: Record<string, unknown>;
  formatJson?: Record<string, unknown>;
}

export interface ReportVisualPatch {
  title?: string;
  type?: ReportVisualType;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
  fieldsJson?: Record<string, unknown>;
  formatJson?: Record<string, unknown>;
}

export type ReportFieldZone =
  | "filters" | "rows" | "cols" | "values"
  | "x" | "y" | "legend" | "tooltip"
  | "measure" | "compare" | "field" | "columns";

export interface ReportDrillInfo {
  label: string;
  count: number;
  tickets: { id: string; date: string; text: string }[];
}

/** Document pivot (report canvas) — mirrors Rust `document::report::Pivot*` */
export interface PivotDimV2 {
  column: string;
  tableId?: string | null;
  /** day | week | month | quarter | year */
  bucket?: string | null;
}

export interface PivotMeasureV2 {
  column: string;
  agg: string;
  showAs?: string;
  tableId?: string | null;
}

export interface PivotFilterV2 {
  column: string;
  tableId?: string | null;
  values: string[];
}

export interface PivotQueryV2 {
  tableId: string;
  rows: PivotDimV2[];
  cols: PivotDimV2[];
  values: PivotMeasureV2[];
  filters: PivotFilterV2[];
}

export interface PivotNodeV2 {
  key: string;
  values: number[];
  totals: number[];
  children: PivotNodeV2[];
}

export interface PivotV2Result {
  colKeys: string[][];
  measures: string[];
  rows: PivotNodeV2[];
  colTotals: number[][];
  grand: number[];
}

/** Optional per-chip options stored in fieldsJson.meta as `{ "rows:วันที่": { bucket: "month" } }` */
export interface ReportFieldMeta {
  bucket?: string;
  agg?: string;
  showAs?: string;
  tableId?: string;
}

// ------------------------------------------------------------------ v2 agent chat (model + report)

export interface ChatToolCall {
  name: string;
  args: Record<string, unknown>;
}

export interface ChatConfirmCard {
  id: string;
  title: string;
  detail: string;
  estimateTokens?: number;
  estimateCost?: number | null;
}

export interface ChatTurnPart {
  type: "text" | "tool" | "confirm";
  text?: string;
  tool?: ChatToolCall;
  confirm?: ChatConfirmCard;
}

export interface DocChatResult {
  parts: ChatTurnPart[];
  tokensIn: number;
  tokensOut: number;
}

export interface AnalysisRunProgress {
  runId: string;
  status: "running" | "done" | "failed" | "cancelled";
  done: number;
  total: number;
  message?: string | null;
}

/** `run_analysis` result: progress + whether the file was saved automatically afterwards */
export interface AnalysisRunOutcome extends AnalysisRunProgress {
  saved: boolean;
  session: FileSession | null;
}

// ------------------------------------------------------------------ v2 analysis settings window

/** Stored analysis definition (snake_case, as in the file — SPEC_v2 §4.2). */
export interface AnalysisDefJson {
  source_table: string;
  text_columns: string[];
  taxonomy?: {
    table: string;
    levels: string[];
    description?: string | null;
    examples?: string | null;
    group_by_source?: string | null;
    group_by_taxonomy?: string | null;
  } | null;
  output_columns: string[];
  carry_columns: string[];
  extra_ai_columns: { name: string; instruction: string }[];
  low_confidence?: number;
}

export interface AnalysisDraft {
  /** null = a new analysis */
  tableId: string | null;
  name: string;
  instruction: string;
  def: AnalysisDefJson;
}
