// Thin wrapper over Tauri invoke/listen (pattern from DocAsk lib/api.ts). Falls back to an
// in-memory mock when the page is not running inside Tauri, or when built with INCASK_MOCK=1.
// The frontend never sees the API key — only hasKey + last 4 chars.

import type {
  AppError,
  AppInfo,
  ClassifyProgress,
  FileSession,
  GatewayInfo,
  GatewayStatus,
  ImportPreview,
  ImportSummary,
  ImportResult,
  DateOrder,
  RecentFile,
  RecoverableFile,
  ReportPattern,
  TrialResult,
  ExportScope,
  IncaskInspect,
  IncaskManifest,
  MergeResult,
  ConfigProjectDiff,
  KeyUsage,
  PivotResult,
  PivotConfig,
  Charts,
  ViewConfig,
  Project,
  ResultsPage,
  ResultsQuery,
  RowInput,
  ColumnSpec,
  TaxonomyImportPreview,
  Role,
  SavedView,
  Service,
  Settings,
  TaxonomyRow,
  TestResult,
  TicketRow,
  UpdateInfo,
  UpdateProgress,
  DocTableSummary,
  DocTableDescribe,
  ImportTableSpec,
  ModelRelationship,
  ModelTable,
  RowBatchResult,
  SavedRelationship,
  SavedTable,
  TableDescription,
  TableFilePreview,
  DocTableImportResult,
  DocTableQuery,
  DocTablePage,
  ReportPage,
  ReportVisual,
  ReportVisualInput,
  ReportVisualPatch,
  PivotQueryV2,
  PivotV2Result,
  DocChatResult,
  AnalysisRunProgress,
  AnalysisRunOutcome,
  AnalysisDraft,
  AnalysisDefJson,
} from "./types";
import { createMockBackend } from "./mock";

export interface EventMap {
  "gateway-status": GatewayStatus;
  "update-progress": UpdateProgress;
  "classify://progress": ClassifyProgress;
  "insight://progress": import("./types").InsightProgress;
  /** v2 Analysis run (Gateway batches): running … then the final done/failed/cancelled */
  "analysis://progress": AnalysisRunProgress;
  /** a .incask double-clicked while IncAsk was already open */
  "open-incask": string;
}

export type EventName = keyof EventMap;
export type Unlisten = () => void;

export interface DrillCell {
  /** (field, value) from the outer row level down to the clicked one */
  path: [string, string][];
  col: [string, string] | null;
}

export interface Backend {
  mock: boolean;
  appInfo(): Promise<AppInfo>;
  getSettings(): Promise<Settings>;
  saveSettings(s: Settings): Promise<Settings>;
  // gateway + key
  getGateway(): Promise<GatewayInfo>;
  setGatewayUrl(url: string): Promise<GatewayInfo>;
  resetGatewayUrl(): Promise<GatewayInfo>;
  /** the key goes to Rust → Windows Credential Manager; it is never stored in the frontend */
  saveApiKey(key: string): Promise<GatewayInfo>;
  removeApiKey(): Promise<GatewayInfo>;
  gatewayStatus(): Promise<GatewayStatus>;
  checkGateway(): Promise<GatewayStatus>;
  gatewayModels(): Promise<string[]>;
  testGateway(model?: string): Promise<TestResult>;
  gatewayKeyUsage(): Promise<KeyUsage | null>;
  checkUpdate(): Promise<UpdateInfo>;
  installUpdate(): Promise<void>;
  // projects + taxonomy (step 3–4)
  listProjects(): Promise<Project[]>;
  createProject(name: string, color?: string): Promise<Project>;
  updateProject(id: string, patch: { name?: string; color?: string }): Promise<Project>;
  /** deletes the project database — cannot be undone */
  deleteProject(id: string): Promise<void>;
  listServices(projectId: string): Promise<Service[]>;
  listTaxonomy(projectId: string, serviceId: string): Promise<TaxonomyRow[]>;
  createService(projectId: string, name: string, columns: string[], color?: string): Promise<Service>;
  updateService(projectId: string, id: string, patch: { name?: string; color?: string }): Promise<Service>;
  deleteService(projectId: string, id: string): Promise<void>;
  setServiceColumns(projectId: string, id: string, columns: ColumnSpec[]): Promise<Service>;
  saveTaxonomyRow(projectId: string, serviceId: string, row: RowInput): Promise<TaxonomyRow>;
  /** tickets currently classified into this category */
  taxonomyRowUsage(projectId: string, rowId: string): Promise<number>;
  /** moveTo = another category of the same service; null = classify those tickets again */
  deleteTaxonomyRow(projectId: string, rowId: string, moveTo: string | null): Promise<number>;
  /** `roles` = what each column is (null → guessed from the headers) */
  previewTaxonomyImport(projectId: string, path: string, service: string | null, roles?: string[] | null): Promise<TaxonomyImportPreview>;
  applyTaxonomyImport(projectId: string, path: string, service: string | null, roles?: string[] | null): Promise<Service[]>;
  saveTaxonomyTemplate(path: string): Promise<void>;
  // import (step 5)
  previewImport(projectId: string, path: string, sheet: string | null): Promise<ImportPreview>;
  importAnalyze(projectId: string, path: string, sheet: string | null, roles: Role[], dateOrder: DateOrder | null): Promise<ImportSummary>;
  importCommit(projectId: string, path: string, sheet: string | null, roles: Role[], dateOrder: DateOrder | null, replace: boolean, patternName: string | null): Promise<ImportResult>;
  listPatterns(projectId: string): Promise<ReportPattern[]>;
  updatePattern(projectId: string, id: string, patch: { name?: string; roles?: Role[] }): Promise<ReportPattern>;
  deletePattern(projectId: string, id: string): Promise<void>;
  // classify (step 6)
  startClassify(projectId: string, importId: string | null): Promise<ClassifyProgress>;
  classifyStatus(projectId: string): Promise<ClassifyProgress | null>;
  pauseClassify(projectId: string): Promise<void>;
  resumeClassify(projectId: string): Promise<ClassifyProgress>;
  cancelClassify(projectId: string): Promise<void>;
  /** clear results of these tickets (or all low/error ones) and classify again */
  reclassify(projectId: string, ticketIds: string[] | null, lowOnly: boolean, includeHuman: boolean): Promise<ClassifyProgress>;
  classifyTrial(projectId: string, path: string, sheet: string | null, roles: Role[], dateOrder: DateOrder | null): Promise<TrialResult>;
  getPref(projectId: string, key: string): Promise<string | null>;
  setPref(projectId: string, key: string, value: string): Promise<void>;
  // results + summary (step 7–8)
  queryResults(projectId: string, q: ResultsQuery): Promise<ResultsPage>;
  /** every column of the imported files */
  sourceColumns(projectId: string): Promise<string[]>;
  /** one or more tickets of the same service → a category of that service; saved as human */
  setCategory(projectId: string, ticketIds: string[], fields: Record<string, string>): Promise<number>;
  /** ต้นเหตุ by hand: user | program | unclear */
  setCause(projectId: string, ticketIds: string[], cause: string): Promise<number>;
  /** a person's value for one extra column; "" = back to the rule / AI value */
  setExtra(projectId: string, ticketIds: string[], name: string, value: string): Promise<number>;
  /** names of the extra result columns the tickets have (from the AI instructions) */
  extraColumns(projectId: string): Promise<string[]>;
  projectMonths(projectId: string): Promise<string[]>;
  pivot(projectId: string, cfg: PivotConfig): Promise<PivotResult>;
  drill(projectId: string, cfg: PivotConfig, cell: DrillCell, limit: number): Promise<{ total: number; rows: TicketRow[] }>;
  pivotCharts(projectId: string, from: string, to: string, filters: PivotConfig["filters"]): Promise<Charts>;
  /** distinct values of a field in the period, for filter chips */
  pivotValues(projectId: string, field: string, from: string, to: string): Promise<string[]>;
  savedViews(projectId: string): Promise<SavedView[]>;
  saveView(projectId: string, id: string | null, name: string, config: ViewConfig): Promise<SavedView>;
  deleteView(projectId: string, id: string): Promise<void>;
  // export (step 9)
  exportDefaultName(projectId: string, scope: ExportScope, ext: string): Promise<string>;
  exportCsv(projectId: string, scope: ExportScope, path: string): Promise<number>;
  exportIncask(projectId: string, scope: ExportScope, path: string): Promise<IncaskManifest>;
  /** returns the file size in bytes */
  exportHtml(projectId: string, scope: ExportScope, path: string): Promise<number>;
  /** Excel รายงานวิเคราะห์ (days / weeks / months per category); returns tickets counted */
  exportAnalysis(projectId: string, scope: ExportScope, path: string): Promise<number>;
  // คำสั่งถึง AI / เกณฑ์ต้นเหตุ
  getCauseConfig(projectId: string): Promise<import("./types").CauseConfig>;
  saveCauseConfig(projectId: string, config: import("./types").CauseConfig): Promise<import("./types").CauseConfig>;
  /** re-decide ต้นเหตุ of classified tickets from the rules (no AI); dryRun only counts */
  applyCauseRules(projectId: string, dryRun: boolean): Promise<import("./types").CauseApplyResult>;
  // สรุปวิเคราะห์รายหมวดด้วย AI
  listInsights(projectId: string, from: string, to: string): Promise<import("./types").Insight[]>;
  /** categories with tickets in the period (largest first) */
  insightCategories(projectId: string, from: string, to: string): Promise<import("./types").InsightCategory[]>;
  analyzeCategories(projectId: string, scope: ExportScope, only: { service: string; values: Record<string, string> }[] | null, missingOnly: boolean): Promise<import("./types").InsightRun>;
  revealFile(path: string): Promise<void>;
  inspectIncask(path: string, projectId: string | null): Promise<IncaskInspect>;
  importIncask(path: string, name: string | null): Promise<Project>;
  mergeIncask(projectId: string, path: string, takeTheirs: boolean): Promise<MergeResult>;
  /** a .incask the app was started with (double-click), once */
  pendingOpenFile(): Promise<string | null>;
  // v2 document session
  fileSession(): Promise<FileSession | null>;
  fileNew(): Promise<FileSession>;
  fileOpen(path: string): Promise<FileSession>;
  fileSave(): Promise<FileSession>;
  fileSaveAs(path: string): Promise<FileSession>;
  fileClose(save: boolean): Promise<void>;
  fileMarkDirty(): Promise<FileSession>;
  listRecentFiles(): Promise<RecentFile[]>;
  removeRecentFile(path: string): Promise<RecentFile[]>;
  listRecoverable(): Promise<RecoverableFile[]>;
  recoverFile(id: string): Promise<FileSession>;
  discardRecovery(id: string): Promise<void>;
  getUiState(path: string): Promise<unknown>;
  setUiState(path: string, stateJson: unknown): Promise<void>;
  fileLockHeartbeat(): Promise<void>;
  // v2 model / data / report (mock-first; Rust commands follow)
  listDocTables(): Promise<DocTableSummary[]>;
  describeDocTable(tableId: string): Promise<DocTableDescribe>;
  importDocTable(path: string, sheet?: string | null): Promise<DocTableImportResult>;
  /** SPEC_v2 step 2 — physical tables in the open `.incask`. */
  listTables(): Promise<ModelTable[]>;
  describeTable(tableId: string): Promise<TableDescription>;
  previewTableFile(path: string, sheet: string | null): Promise<TableFilePreview>;
  importTable(spec: ImportTableSpec): Promise<RowBatchResult>;
  appendRows(tableId: string, path: string, sheet: string | null): Promise<RowBatchResult>;
  renameTable(tableId: string, name: string): Promise<SavedTable>;
  deleteTable(tableId: string): Promise<FileSession>;
  setKeyColumn(tableId: string, column: string | null): Promise<SavedTable>;
  setTableBox(tableId: string, x: number, y: number, collapsed: boolean): Promise<SavedTable>;
  listRelationships(): Promise<ModelRelationship[]>;
  createRelationship(fromTable: string, fromCol: string, toTable: string, toCol: string): Promise<SavedRelationship>;
  updateRelationship(id: string, cardinality: string | null, active: boolean | null): Promise<SavedRelationship>;
  deleteRelationship(id: string): Promise<FileSession>;
  queryDocTable(q: DocTableQuery): Promise<DocTablePage>;
  /** every row of the Data-view query (ticked columns, joins, search) → CSV file; returns rows written */
  exportDocTableCsv(q: DocTableQuery, path: string): Promise<number>;
  listReportPages(): Promise<ReportPage[]>;
  createPage(name: string): Promise<ReportPage>;
  listVisuals(pageId: string): Promise<ReportVisual[]>;
  createVisual(input: ReportVisualInput): Promise<ReportVisual>;
  updateVisual(id: string, patch: ReportVisualPatch): Promise<ReportVisual>;
  deleteVisual(id: string): Promise<void>;
  pivotQueryV2(query: PivotQueryV2): Promise<PivotV2Result>;
  modelChat(message: string, history?: { role: "user" | "assistant"; text: string }[]): Promise<DocChatResult>;
  reportChat(message: string, history?: { role: "user" | "assistant"; text: string }[]): Promise<DocChatResult>;
  runAnalysis(tableId: string, newRowsOnly?: boolean): Promise<AnalysisRunOutcome>;
  cancelAnalysis(): Promise<void>;
  /** settings window: stored definition, or defaults for a new analysis on `source` */
  analysisDraft(tableId?: string | null, source?: string | null): Promise<AnalysisDraft>;
  /** create (no tableId) or update; returns the analysis table id */
  saveAnalysis(input: { tableId: string | null; name: string; def: AnalysisDefJson; instruction: string }): Promise<string>;
  /** Convert a v0.6 project sqlite (by id or path) into a new `.incask` at dest */
  importLegacyProject(opts: { projectId?: string | null; path?: string | null; dest: string }): Promise<{
    path: string;
    importedRows: number;
    referenceRows: number;
    analysisRows: number;
  }>;
  // config backup (step 10)
  /** projectIds null = every project */
  exportConfig(projectIds: string[] | null, path: string): Promise<number>;
  configDiff(path: string): Promise<ConfigProjectDiff[]>;
  configApply(path: string): Promise<ConfigProjectDiff[]>;
  pickFile(filters: { name: string; extensions: string[] }[]): Promise<string | null>;
  pickSavePath(defaultName: string, filters: { name: string; extensions: string[] }[]): Promise<string | null>;
  on<E extends EventName>(event: E, cb: (payload: EventMap[E]) => void): Promise<Unlisten>;
}

function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function toAppError(e: unknown): AppError {
  if (e && typeof e === "object" && "message" in e) {
    const o = e as { code?: string; message: string; status?: number };
    return { code: o.code ?? "unknown", message: String(o.message), status: o.status };
  }
  return { code: "unknown", message: String(e) };
}

export function errMsg(e: unknown): string {
  return toAppError(e).message;
}

function createTauriBackend(): Backend {
  const core = import("@tauri-apps/api/core");
  const ev = import("@tauri-apps/api/event");
  const dialog = import("@tauri-apps/plugin-dialog");

  const call = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
    const { invoke } = await core;
    try {
      return await invoke<T>(cmd, args);
    } catch (e) {
      throw toAppError(e);
    }
  };

  return {
    mock: false,
    appInfo: () => call("app_info"),
    getSettings: () => call("get_settings"),
    saveSettings: (settings) => call("save_settings", { settings }),
    getGateway: () => call("get_gateway"),
    setGatewayUrl: (url) => call("set_gateway_url", { url }),
    resetGatewayUrl: () => call("reset_gateway_url"),
    saveApiKey: (key) => call("save_api_key", { key }),
    removeApiKey: () => call("remove_api_key"),
    gatewayStatus: () => call("gateway_status"),
    checkGateway: () => call("check_gateway"),
    gatewayModels: () => call("gateway_models"),
    testGateway: (model) => call("test_gateway", { model: model ?? null }),
    gatewayKeyUsage: () => call("gateway_key_usage"),
    checkUpdate: () => call("check_update"),
    installUpdate: () => call("install_update"),
    listProjects: () => call("list_projects"),
    createProject: (name, color) => call("create_project", { name, color: color ?? null }),
    updateProject: (id, patch) => call("update_project", { id, name: patch.name ?? null, color: patch.color ?? null }),
    deleteProject: (id) => call("delete_project", { id }),
    listServices: (projectId) => call("list_services", { projectId }),
    listTaxonomy: (projectId, serviceId) => call("list_taxonomy", { projectId, serviceId }),
    createService: (projectId, name, columns, color) => call("create_service", { projectId, name, columns, color: color ?? null }),
    updateService: (projectId, id, patch) => call("update_service", { projectId, id, name: patch.name ?? null, color: patch.color ?? null }),
    deleteService: (projectId, id) => call("delete_service", { projectId, id }),
    setServiceColumns: (projectId, id, columns) => call("set_service_columns", { projectId, id, columns }),
    saveTaxonomyRow: (projectId, serviceId, row) => call("save_taxonomy_row", { projectId, serviceId, row }),
    taxonomyRowUsage: (projectId, rowId) => call("taxonomy_row_usage", { projectId, rowId }),
    deleteTaxonomyRow: (projectId, rowId, moveTo) => call("delete_taxonomy_row", { projectId, rowId, moveTo }),
    previewTaxonomyImport: (projectId, path, service, roles) => call("preview_taxonomy_import", { projectId, path, service, roles: roles ?? null }),
    applyTaxonomyImport: (projectId, path, service, roles) => call("apply_taxonomy_import", { projectId, path, service, roles: roles ?? null }),
    saveTaxonomyTemplate: (path) => call("save_taxonomy_template", { path }),
    previewImport: (projectId, path, sheet) => call("import_preview", { projectId, path, sheet }),
    importAnalyze: (projectId, path, sheet, roles, dateOrder) => call("import_analyze", { projectId, path, sheet, roles, dateOrder }),
    importCommit: (projectId, path, sheet, roles, dateOrder, replace, patternName) => call("import_commit", { projectId, path, sheet, roles, dateOrder, replace, patternName }),
    listPatterns: (projectId) => call("list_patterns", { projectId }),
    updatePattern: (projectId, id, patch) => call("update_pattern", { projectId, id, name: patch.name ?? null, roles: patch.roles ?? null }),
    deletePattern: (projectId, id) => call("delete_pattern", { projectId, id }),
    startClassify: (projectId, importId) => call("start_classify", { projectId, importId }),
    classifyStatus: (projectId) => call("classify_status", { projectId }),
    pauseClassify: (projectId) => call("pause_classify", { projectId }),
    resumeClassify: (projectId) => call("resume_classify", { projectId }),
    cancelClassify: (projectId) => call("cancel_classify", { projectId }),
    reclassify: (projectId, ticketIds, lowOnly, includeHuman) => call("reclassify", { projectId, ticketIds, lowOnly, includeHuman }),
    classifyTrial: (projectId, path, sheet, roles, dateOrder) => call("classify_trial", { projectId, path, sheet, roles, dateOrder }),
    getPref: (projectId, key) => call("get_pref", { projectId, key }),
    setPref: (projectId, key, value) => call("set_pref", { projectId, key, value }),
    queryResults: (projectId, query) => call("query_results", { projectId, query: { ...query, filters: query.filters ?? [], sort: query.sort ?? null, desc: !!query.desc } }),
    sourceColumns: (projectId) => call("source_columns", { projectId }),
    setCategory: (projectId, ticketIds, fields) => call("set_category", { projectId, ticketIds, fields }),
    setCause: (projectId, ticketIds, cause) => call("set_cause", { projectId, ticketIds, cause }),
    setExtra: (projectId, ticketIds, name, value) => call("set_extra", { projectId, ticketIds, name, value }),
    extraColumns: (projectId) => call("extra_columns", { projectId }),
    projectMonths: (projectId) => call("project_months", { projectId }),
    pivot: (projectId, cfg) => call("pivot_query", { projectId, config: cfg }),
    drill: (projectId, cfg, cell, limit) => call("pivot_drill", { projectId, config: cfg, cell, limit }),
    pivotCharts: (projectId, from, to, filters) => call("pivot_charts", { projectId, from, to, filters }),
    pivotValues: (projectId, field, from, to) => call("pivot_values", { projectId, field, from, to }),
    savedViews: (projectId) => call("list_views", { projectId }),
    saveView: (projectId, id, name, config) => call("save_view", { projectId, id, name, config }),
    deleteView: (projectId, id) => call("delete_view", { projectId, id }),
    exportConfig: (projectIds, path) => call("export_config", { projectIds, path }),
    configDiff: (path) => call("config_diff", { path }),
    configApply: (path) => call("config_apply", { path }),
    exportDefaultName: (projectId, scope, ext) => call("export_default_name", { projectId, scope, ext }),
    exportCsv: (projectId, scope, path) => call("export_csv", { projectId, scope, path }),
    exportIncask: (projectId, scope, path) => call("export_incask", { projectId, scope, path }),
    exportHtml: (projectId, scope, path) => call("export_html", { projectId, scope, path }),
    exportAnalysis: (projectId, scope, path) => call("export_analysis", { projectId, scope, path }),
    listInsights: (projectId, from, to) => call("list_insights", { projectId, from, to }),
    getCauseConfig: (projectId) => call("get_cause_config", { projectId }),
    saveCauseConfig: (projectId, config) => call("save_cause_config", { projectId, config }),
    applyCauseRules: (projectId, dryRun) => call("apply_cause_rules", { projectId, dryRun }),
    insightCategories: (projectId, from, to) => call("insight_categories", { projectId, from, to }),
    analyzeCategories: (projectId, scope, only, missingOnly) => call("analyze_categories", { projectId, scope, only, missingOnly }),
    revealFile: (path) => call("reveal_file", { path }),
    inspectIncask: (path, projectId) => call("inspect_incask", { path, projectId }),
    importIncask: (path, name) => call("import_incask", { path, name }),
    mergeIncask: (projectId, path, takeTheirs) => call("merge_incask", { projectId, path, takeTheirs }),
    pendingOpenFile: () => call("pending_open_file"),
    fileSession: () => call("file_session"),
    fileNew: () => call("file_new"),
    fileOpen: (path) => call("file_open", { path }),
    fileSave: () => call("file_save"),
    fileSaveAs: (path) => call("file_save_as", { path }),
    fileClose: (save) => call("file_close", { save }),
    fileMarkDirty: () => call("file_mark_dirty"),
    listRecentFiles: () => call("list_recent_files"),
    removeRecentFile: (path) => call("remove_recent_file", { path }),
    listRecoverable: () => call("list_recoverable"),
    recoverFile: (id) => call("recover_file", { id }),
    discardRecovery: (id) => call("discard_recovery", { id }),
    getUiState: (path) => call("get_ui_state", { path }),
    setUiState: (path, stateJson) => call("set_ui_state", { path, stateJson }),
    fileLockHeartbeat: () => call("file_lock_heartbeat"),
    listDocTables: () => call("list_doc_tables"),
    describeDocTable: (tableId) => call("describe_doc_table", { tableId }),
    importDocTable: (path, sheet) => call("import_doc_table", { path, sheet: sheet ?? null }),
    listTables: () => call("list_tables"),
    describeTable: (tableId) => call("describe_table", { tableId }),
    previewTableFile: (path, sheet) => call("preview_table_file", { path, sheet }),
    importTable: (spec) => call("import_table", { spec }),
    appendRows: (tableId, path, sheet) => call("append_rows", { tableId, path, sheet }),
    renameTable: (tableId, name) => call("rename_table", { tableId, name }),
    deleteTable: (tableId) => call("delete_table", { tableId }),
    setKeyColumn: (tableId, column) => call("set_key_column", { tableId, column }),
    setTableBox: (tableId, x, y, collapsed) => call("set_table_box", { tableId, x, y, collapsed }),
    listRelationships: () => call("list_relationships"),
    createRelationship: (fromTable, fromCol, toTable, toCol) => call("create_relationship", { fromTable, fromCol, toTable, toCol }),
    updateRelationship: (id, cardinality, active) => call("update_relationship", { id, cardinality, active }),
    deleteRelationship: (id) => call("delete_relationship", { id }),
    queryDocTable: (q) => call("query_doc_table", { query: q }),
    exportDocTableCsv: (q, path) => call("export_doc_table_csv", { query: q, path }),
    listReportPages: () => call("list_report_pages"),
    createPage: (name) => call("create_report_page", { name }),
    listVisuals: (pageId) => call("list_visuals", { pageId }),
    createVisual: (input) => call("create_visual", { input }),
    updateVisual: (id, patch) => call("update_visual", { id, patch }),
    deleteVisual: (id) => call("delete_visual", { id }),
    pivotQueryV2: (query) => call("pivot_query_v2", { query }),
    modelChat: (message, history) => call("model_chat", { message, history: history ?? [] }),
    reportChat: (message, history) => call("report_chat", { message, history: history ?? [] }),
    runAnalysis: (tableId, newRowsOnly) => call("run_analysis", { tableId, newRowsOnly: !!newRowsOnly }),
    cancelAnalysis: () => call("cancel_analysis"),
    analysisDraft: (tableId, source) => call("analysis_draft", { tableId: tableId ?? null, source: source ?? null }),
    saveAnalysis: (input) => call("save_analysis", { tableId: input.tableId, name: input.name, def: input.def, instruction: input.instruction }),
    importLegacyProject: (opts) =>
      call("import_legacy_project", {
        projectId: opts.projectId ?? null,
        path: opts.path ?? null,
        dest: opts.dest,
      }),
    pickFile: async (filters) => {
      const { open } = await dialog;
      const r = await open({ multiple: false, directory: false, filters });
      return typeof r === "string" ? r : null;
    },
    pickSavePath: async (defaultName, filters) => {
      const { save } = await dialog;
      return (await save({ defaultPath: defaultName, filters })) ?? null;
    },
    on: async (event, cb) => {
      const { listen } = await ev;
      return listen(event, (e) => cb(e.payload as never));
    },
  };
}

export const api: Backend = !inTauri() || __INCASK_MOCK__ ? createMockBackend() : createTauriBackend();
