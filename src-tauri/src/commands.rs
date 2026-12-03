//! Tauri commands — the only surface the frontend can reach.
//! Gateway calls, file access and the API key live exclusively on this side.
//! Step 1: app info, settings, Gateway/key and connection test (ported from DocAsk's commands).

use crate::config::{self, GatewayInfo, Settings};
use crate::db::projects::{Project, Registry};
use crate::errors::{AppError, AppResult};
use crate::gateway_test::{self, TestResult};
use crate::{llm, secrets};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayStatus {
    pub state: String, // unknown | ok | unreachable | error
    pub message: Option<String>,
    pub checked_at: i64,
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    /// classification jobs of this session, by project id
    pub jobs: Mutex<std::collections::HashMap<String, std::sync::Arc<crate::classify::Shared>>>,
    /// a .incask passed on the command line at start (double-click)
    pub pending_open: Mutex<Option<String>>,
    pub projects: Mutex<Registry>,
    pub status: Mutex<GatewayStatus>,
    /// v2 open document (working copy)
    pub document: Mutex<Option<crate::document::Session>>,
}

impl AppState {
    pub fn new() -> AppResult<Self> {
        std::fs::create_dir_all(config::data_dir())?;
        std::fs::create_dir_all(config::projects_dir())?;
        std::fs::create_dir_all(config::work_dir())?;
        std::fs::create_dir_all(config::recovery_dir())?;
        std::fs::create_dir_all(config::ui_state_dir())?;
        Ok(Self {
            settings: Mutex::new(Settings::load()),
            jobs: Mutex::new(std::collections::HashMap::new()),
            pending_open: Mutex::new(incask_arg(std::env::args())),
            projects: Mutex::new(Registry::load(&config::projects_dir())?),
            status: Mutex::new(GatewayStatus { state: "unknown".into(), message: None, checked_at: 0 }),
            document: Mutex::new(None),
        })
    }
}

type S<'a> = State<'a, AppState>;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ------------------------------------------------------------------ app / settings

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: String,
    data_dir: String,
    mock: bool,
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppInfo {
    AppInfo { version: app.package_info().version.to_string(), data_dir: config::data_dir().to_string_lossy().into_owned(), mock: false }
}

#[tauri::command]
pub fn get_settings(state: S<'_>) -> Settings {
    state.settings.lock().clone()
}

/// Saves everything except the Gateway URL (changed only through `set_gateway_url`, which validates
/// it) and the test bookkeeping (written only by `test_gateway`).
#[tauri::command]
pub fn save_settings(state: S<'_>, settings: Settings) -> AppResult<Settings> {
    let mut cur = state.settings.lock();
    let next = merge_settings(&cur, settings);
    next.save()?;
    *cur = next.clone();
    Ok(next)
}

/// What the frontend may change through `save_settings`: everything but the Gateway URL and
/// the connection-test bookkeeping. Choosing a model other than the one last tested clears the result.
pub fn merge_settings(cur: &Settings, incoming: Settings) -> Settings {
    let keep = cur.last_test_model.as_deref() == Some(incoming.model.trim());
    let chat_model = if incoming.chat_model.trim().is_empty() {
        cur.chat_model.clone()
    } else {
        incoming.chat_model.clone()
    };
    Settings {
        gateway_url: cur.gateway_url.clone(),
        last_test_at: if keep { cur.last_test_at } else { None },
        last_test_ok: if keep { cur.last_test_ok } else { None },
        last_test_model: if keep { cur.last_test_model.clone() } else { None },
        recent_files: cur.recent_files.clone(),
        chat_model,
        ..incoming
    }
    .sanitize()
}

// ------------------------------------------------------------------ gateway + key

fn gateway_info(state: &AppState) -> GatewayInfo {
    let s = state.settings.lock().clone();
    let (has_key, key_last4) = secrets::key_status();
    GatewayInfo {
        group_name: config::GROUP_NAME.into(),
        url: s.gateway_base(),
        default_url: config::DEFAULT_GATEWAY_URL.into(),
        has_key,
        key_last4,
        model: s.model,
        last_test_at: s.last_test_at,
        last_test_ok: s.last_test_ok,
    }
}

#[tauri::command]
pub fn get_gateway(state: S<'_>) -> GatewayInfo {
    gateway_info(&state)
}

#[tauri::command]
pub fn set_gateway_url(state: S<'_>, url: String) -> AppResult<GatewayInfo> {
    let base = config::validate_gateway_url(&url)?;
    {
        let mut s = state.settings.lock();
        if s.gateway_url != base {
            s.gateway_url = base;
            s.last_test_at = None;
            s.last_test_ok = None;
            s.last_test_model = None;
            s.save()?;
        }
    }
    Ok(gateway_info(&state))
}

#[tauri::command]
pub fn reset_gateway_url(state: S<'_>) -> AppResult<GatewayInfo> {
    set_gateway_url(state, config::DEFAULT_GATEWAY_URL.into())
}

/// The key goes straight to Windows Credential Manager; only "has key" + last 4 come back.
#[tauri::command]
pub fn save_api_key(state: S<'_>, key: String) -> AppResult<GatewayInfo> {
    secrets::set_key(&key)?;
    drop(key);
    {
        let mut s = state.settings.lock();
        s.last_test_at = None;
        s.last_test_ok = None;
        s.last_test_model = None;
        s.save()?;
    }
    Ok(gateway_info(&state))
}

#[tauri::command]
pub fn remove_api_key(state: S<'_>) -> AppResult<GatewayInfo> {
    secrets::delete_key()?;
    *state.status.lock() = GatewayStatus { state: "unknown".into(), message: None, checked_at: now_ms() };
    Ok(gateway_info(&state))
}

async fn do_check(app: &AppHandle) -> GatewayStatus {
    let state = app.state::<AppState>();
    let base = state.settings.lock().gateway_base();
    let st = match secrets::get_key() {
        Ok(Some(key)) => match llm::list_models(&base, &key).await {
            Ok(_) => GatewayStatus { state: "ok".into(), message: None, checked_at: now_ms() },
            Err(e) if e.is_unreachable() => GatewayStatus { state: "unreachable".into(), message: Some(e.message), checked_at: now_ms() },
            Err(e) => GatewayStatus { state: "error".into(), message: Some(e.message), checked_at: now_ms() },
        },
        Ok(None) => GatewayStatus { state: "error".into(), message: Some(AppError::no_key().message), checked_at: now_ms() },
        Err(e) => GatewayStatus { state: "error".into(), message: Some(e.message), checked_at: now_ms() },
    };
    *state.status.lock() = st.clone();
    let _ = app.emit("gateway-status", st.clone());
    st
}

#[tauri::command]
pub async fn check_gateway(app: AppHandle) -> AppResult<GatewayStatus> {
    Ok(do_check(&app).await)
}

/// Cached for 25 s so pages can poll it cheaply.
#[tauri::command]
pub async fn gateway_status(app: AppHandle) -> AppResult<GatewayStatus> {
    let cached = app.state::<AppState>().status.lock().clone();
    if now_ms() - cached.checked_at < 25_000 {
        return Ok(cached);
    }
    Ok(do_check(&app).await)
}

/// Model ids from the Gateway (`/v1/models`); DocAsk's default list when the Gateway lists none.
#[tauri::command]
pub async fn gateway_models(app: AppHandle) -> AppResult<Vec<String>> {
    let base = app.state::<AppState>().settings.lock().gateway_base();
    let key = secrets::require_key()?;
    let mut ids = llm::list_models(&base, &key).await?;
    if ids.is_empty() {
        ids = config::MODEL_IDS.iter().map(|s| s.to_string()).collect();
    }
    Ok(ids)
}

/// "Reply exactly: GOSOFT LITELLM OK" against one model (default: the model in Settings).
#[tauri::command]
pub async fn test_gateway(app: AppHandle, model: Option<String>) -> AppResult<TestResult> {
    let key = secrets::require_key()?;
    let (url, model) = {
        let s = app.state::<AppState>().settings.lock().clone();
        (s.chat_url(), model.filter(|m| !m.trim().is_empty()).unwrap_or(s.model))
    };
    let r = gateway_test::test_model(&url, &model, &key).await;
    let state = app.state::<AppState>();
    {
        let mut s = state.settings.lock();
        s.last_test_at = Some(now_ms());
        s.last_test_ok = Some(r.ok);
        s.last_test_model = Some(r.model.clone());
        s.save()?;
    }
    let (st, msg) = if r.ok {
        ("ok", None)
    } else if r.unreachable {
        ("unreachable", r.error.clone())
    } else {
        ("error", r.error.clone())
    };
    let status = GatewayStatus { state: st.into(), message: msg, checked_at: now_ms() };
    *state.status.lock() = status.clone();
    let _ = app.emit("gateway-status", status);
    Ok(r)
}

/// Usage/budget for the current key (LiteLLM `/key/info`). `Ok(None)` = the Gateway doesn't report it.
#[tauri::command]
pub async fn gateway_key_usage(app: AppHandle) -> AppResult<Option<llm::KeyUsage>> {
    let base = app.state::<AppState>().settings.lock().gateway_base();
    let key = secrets::require_key()?;
    llm::key_info(&base, &key).await
}

// ------------------------------------------------------------------ projects

#[tauri::command]
pub fn list_projects(state: S<'_>) -> Vec<Project> {
    state.projects.lock().list()
}

#[tauri::command]
pub fn create_project(state: S<'_>, name: String, color: Option<String>) -> AppResult<Project> {
    state.projects.lock().create(&name, color.as_deref())
}

#[tauri::command]
pub fn update_project(state: S<'_>, id: String, name: Option<String>, color: Option<String>) -> AppResult<Project> {
    state.projects.lock().update(&id, name.as_deref(), color.as_deref())
}

/// Deletes the project file. If it was the last-opened project, app.json forgets it.
#[tauri::command]
pub fn delete_project(state: S<'_>, id: String) -> AppResult<()> {
    state.projects.lock().delete(&id)?;
    let mut s = state.settings.lock();
    if s.last_project_id.as_deref() == Some(id.as_str()) {
        s.last_project_id = None;
        s.save()?;
    }
    Ok(())
}

fn open_project(state: &AppState, id: &str) -> AppResult<rusqlite::Connection> {
    let path = {
        let reg = state.projects.lock();
        reg.get(id)?;
        reg.db_path(id)?
    };
    crate::db::open(&path)
}

// ------------------------------------------------------------------ services + categories (SPEC §7)

use crate::taxonomy::{self, ColumnSpec, ImportPreview, RowInput, Service, TaxonomyRow};

#[tauri::command]
pub fn list_services(state: S<'_>, project_id: String) -> AppResult<Vec<Service>> {
    taxonomy::list_services(&open_project(&state, &project_id)?)
}

#[tauri::command]
pub fn project_months(state: S<'_>, project_id: String) -> AppResult<Vec<String>> {
    taxonomy::project_months(&open_project(&state, &project_id)?)
}

#[tauri::command]
pub fn list_taxonomy(state: S<'_>, project_id: String, service_id: String) -> AppResult<Vec<TaxonomyRow>> {
    taxonomy::list_taxonomy(&open_project(&state, &project_id)?, &service_id)
}

#[tauri::command]
pub fn create_service(state: S<'_>, project_id: String, name: String, color: Option<String>, columns: Vec<String>) -> AppResult<Service> {
    taxonomy::create_service(&open_project(&state, &project_id)?, &name, color.as_deref(), &columns)
}

#[tauri::command]
pub fn update_service(state: S<'_>, project_id: String, id: String, name: Option<String>, color: Option<String>) -> AppResult<Service> {
    taxonomy::update_service(&mut open_project(&state, &project_id)?, &id, name.as_deref(), color.as_deref())
}

#[tauri::command]
pub fn delete_service(state: S<'_>, project_id: String, id: String) -> AppResult<()> {
    taxonomy::delete_service(&open_project(&state, &project_id)?, &id)
}

#[tauri::command]
pub fn set_service_columns(state: S<'_>, project_id: String, id: String, columns: Vec<ColumnSpec>) -> AppResult<Service> {
    taxonomy::set_columns(&mut open_project(&state, &project_id)?, &id, &columns)
}

#[tauri::command]
pub fn save_taxonomy_row(state: S<'_>, project_id: String, service_id: String, row: RowInput) -> AppResult<TaxonomyRow> {
    taxonomy::save_row(&mut open_project(&state, &project_id)?, &service_id, &row)
}

#[tauri::command]
pub fn taxonomy_row_usage(state: S<'_>, project_id: String, row_id: String) -> AppResult<usize> {
    Ok(taxonomy::row_usage(&open_project(&state, &project_id)?, &row_id)?.len())
}

#[tauri::command]
pub fn delete_taxonomy_row(state: S<'_>, project_id: String, row_id: String, move_to: Option<String>) -> AppResult<usize> {
    taxonomy::delete_row(&mut open_project(&state, &project_id)?, &row_id, move_to.as_deref())
}

#[tauri::command]
pub fn preview_taxonomy_import(state: S<'_>, project_id: String, path: String, service: Option<String>, roles: Option<Vec<String>>) -> AppResult<ImportPreview> {
    taxonomy::preview_import(&open_project(&state, &project_id)?, std::path::Path::new(&path), service.as_deref(), roles.as_deref())
}

#[tauri::command]
pub fn apply_taxonomy_import(state: S<'_>, project_id: String, path: String, service: Option<String>, roles: Option<Vec<String>>) -> AppResult<Vec<Service>> {
    taxonomy::apply_import(&mut open_project(&state, &project_id)?, std::path::Path::new(&path), service.as_deref(), roles.as_deref())
}

#[tauri::command]
pub fn save_taxonomy_template(path: String) -> AppResult<()> {
    taxonomy::write_template(std::path::Path::new(&path))
}

// ------------------------------------------------------------------ ticket import (SPEC §5)

use crate::ingest::{self, dates::DateOrder, patterns::{self, Pattern, Role, RoleMap}};

#[tauri::command]
pub fn import_preview(state: S<'_>, project_id: String, path: String, sheet: Option<String>) -> AppResult<ingest::Preview> {
    ingest::preview(&open_project(&state, &project_id)?, std::path::Path::new(&path), sheet.as_deref())
}

#[tauri::command]
pub fn import_analyze(state: S<'_>, project_id: String, path: String, sheet: Option<String>, roles: Vec<Role>, date_order: Option<DateOrder>) -> AppResult<ingest::Summary> {
    let conn = open_project(&state, &project_id)?;
    let p = ingest::load(std::path::Path::new(&path), sheet.as_deref())?;
    ingest::analyze(&conn, &p, &roles, date_order)
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn import_commit(
    state: S<'_>,
    project_id: String,
    path: String,
    sheet: Option<String>,
    roles: Vec<Role>,
    date_order: Option<DateOrder>,
    replace: bool,
    pattern_name: Option<String>,
) -> AppResult<ingest::ImportResult> {
    let mut conn = open_project(&state, &project_id)?;
    let p = ingest::load(std::path::Path::new(&path), sheet.as_deref())?;
    let opts = ingest::CommitOptions { roles: &roles, date_order, replace, pattern_name: pattern_name.as_deref().filter(|n| !n.trim().is_empty()) };
    ingest::commit(&mut conn, &p, &opts)
}

#[tauri::command]
pub fn list_patterns(state: S<'_>, project_id: String) -> AppResult<Vec<Pattern>> {
    patterns::list(&open_project(&state, &project_id)?)
}

#[tauri::command]
pub fn update_pattern(state: S<'_>, project_id: String, id: String, name: Option<String>, roles: Option<Vec<Role>>) -> AppResult<Pattern> {
    let conn = open_project(&state, &project_id)?;
    let p = patterns::get(&conn, &id)?;
    let map = roles.map(|r| RoleMap::from_roles(&p.headers, &r));
    patterns::update(&conn, &id, name.as_deref(), map.as_ref())
}

#[tauri::command]
pub fn delete_pattern(state: S<'_>, project_id: String, id: String) -> AppResult<()> {
    patterns::delete(&open_project(&state, &project_id)?, &id)
}

// ------------------------------------------------------------------ classification (SPEC §6)

use crate::classify::{self, JobConfig, Progress, Shared, TrialResult};
use std::sync::Arc;

struct TauriSink {
    app: AppHandle,
}

impl classify::Sink for TauriSink {
    fn progress(&self, p: &Progress) {
        let _ = self.app.emit("classify://progress", p);
    }
    fn finished(&self, p: &Progress) {
        if p.status == "done" {
            use tauri_plugin_notification::NotificationExt;
            let _ = self.app.notification().builder().title("IncAsk").body(format!("จัดหมวดเสร็จ {} แถว · ไม่มั่นใจ {}", p.done, p.low)).show();
        }
    }
}

fn job_config(state: &AppState, conn: &rusqlite::Connection) -> JobConfig {
    let s = state.settings.lock().clone();
    JobConfig {
        model: s.model,
        batch_size: s.batch_size as usize,
        concurrency: s.concurrency as usize,
        low_threshold: crate::db::low_threshold(conn),
        backoff_base: std::time::Duration::from_secs(2),
        restore_after: std::time::Duration::from_secs(60),
    }
}

/// Start (or continue) the project's classification job in the background.
fn spawn_job(app: &AppHandle, project_id: &str, import_id: Option<String>, kind: &str, resume_run: Option<Progress>) -> AppResult<Progress> {
    let state = app.state::<AppState>();
    if let Some(j) = state.jobs.lock().get(project_id) {
        if j.is_active() {
            return Err(AppError::new("job_running", "มีงานจัดหมวดของโปรเจกต์นี้อยู่แล้ว — หยุดหรือรอให้เสร็จก่อน"));
        }
    }
    let key = secrets::require_key()?;
    let conn = open_project(&state, project_id)?;
    let cfg = job_config(&state, &conn);
    let url = state.settings.lock().chat_url();
    let (file_name, pattern_name): (String, Option<String>) = match &import_id {
        Some(id) => conn
            .query_row(
                "SELECT COALESCE(i.file_name,''), p.name FROM imports i LEFT JOIN report_patterns p ON p.id = i.pattern_id WHERE i.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_default(),
        None => (if kind == "reclassify" { "จัดใหม่".into() } else { String::new() }, None),
    };
    let mut p = resume_run.unwrap_or(Progress {
        run_id: format!("run-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
        project_id: project_id.to_string(),
        file_name,
        pattern_name,
        status: "running".into(),
        total: 0,
        done: 0,
        ai: 0,
        cached: 0,
        low: 0,
        error: 0,
        eta_sec: None,
        concurrency: cfg.concurrency,
        recent: vec![],
        message: None,
        tokens_in: 0,
        tokens_out: 0,
        cost: None,
    });
    p.status = "running".into();
    p.message = None;
    p.concurrency = cfg.concurrency;
    let shared = Shared::new(p);
    state.jobs.lock().insert(project_id.to_string(), shared.clone());
    let job = classify::Job {
        conn: Arc::new(Mutex::new(conn)),
        shared: shared.clone(),
        llm: classify::gateway_llm(url, key, cfg.model.clone()),
        cfg,
        sink: Arc::new(TauriSink { app: app.clone() }),
        import_id,
        kind: kind.to_string(),
    };
    tauri::async_runtime::spawn(classify::run(job));
    Ok(shared.snapshot())
}

#[tauri::command]
pub fn start_classify(app: AppHandle, project_id: String, import_id: Option<String>) -> AppResult<Progress> {
    spawn_job(&app, &project_id, import_id, "full", None)
}

/// The running job, else the project's last run (an unfinished one shows as paused).
#[tauri::command]
pub fn classify_status(state: S<'_>, project_id: String) -> AppResult<Option<Progress>> {
    if let Some(j) = state.jobs.lock().get(&project_id) {
        return Ok(Some(j.snapshot()));
    }
    classify::last_run(&open_project(&state, &project_id)?, &project_id)
}

#[tauri::command]
pub fn pause_classify(app: AppHandle, project_id: String) -> AppResult<()> {
    if let Some(j) = app.state::<AppState>().jobs.lock().get(&project_id) {
        j.pause();
        let _ = app.emit("classify://progress", j.snapshot());
    }
    Ok(())
}

/// Un-pause a job of this session, or continue an unfinished run from an earlier session.
#[tauri::command]
pub fn resume_classify(app: AppHandle, project_id: String) -> AppResult<Progress> {
    let state = app.state::<AppState>();
    let live = state.jobs.lock().get(&project_id).cloned();
    if let Some(j) = live.filter(|j| j.is_active()) {
        secrets::require_key()?;
        j.resume();
        let _ = app.emit("classify://progress", j.snapshot());
        return Ok(j.snapshot());
    }
    let conn = open_project(&state, &project_id)?;
    let resume = classify::last_run(&conn, &project_id)?.filter(|p| p.status == "paused");
    let import_id: Option<String> = match &resume {
        Some(p) => conn.query_row("SELECT import_id FROM runs WHERE id = ?1", [&p.run_id], |r| r.get(0)).unwrap_or(None),
        None => None,
    };
    drop(conn);
    spawn_job(&app, &project_id, import_id, "full", resume)
}

#[tauri::command]
pub fn cancel_classify(state: S<'_>, project_id: String) -> AppResult<()> {
    if let Some(j) = state.jobs.lock().get(&project_id) {
        j.cancel();
        return Ok(());
    }
    // an unfinished run from an earlier session: just close it
    let conn = open_project(&state, &project_id)?;
    conn.execute("UPDATE runs SET status = 'cancelled', finished_at = datetime('now') WHERE status IN ('running','paused')", [])?;
    Ok(())
}

/// "จัดใหม่": clear the chosen tickets' results and classify them again. Rows edited by a person
/// are kept unless include_human.
#[tauri::command]
pub fn reclassify(app: AppHandle, project_id: String, ticket_ids: Option<Vec<String>>, low_only: bool, include_human: bool) -> AppResult<Progress> {
    let state = app.state::<AppState>();
    {
        let conn = open_project(&state, &project_id)?;
        let thr = crate::db::low_threshold(&conn);
        let human = if include_human { "" } else { " AND source != 'human'" };
        match ticket_ids {
            Some(ids) => {
                let mut st = conn.prepare(&format!("DELETE FROM classifications WHERE ticket_id = ?1 AND source != 'unknown_service'{human}"))?;
                for id in ids {
                    st.execute([id])?;
                }
            }
            None if low_only => {
                conn.execute(&format!("DELETE FROM classifications WHERE (confidence < ?1 OR source = 'error') AND source != 'unknown_service'{human}"), [thr])?;
            }
            None => return Err(AppError::new("invalid", "เลือกแถวที่จะจัดใหม่ก่อน")),
        }
    }
    spawn_job(&app, &project_id, None, "reclassify", None)
}

/// "ลองจัด 20 แถว": 20 rows of the file spread over its services, classified but not saved.
#[tauri::command]
pub async fn classify_trial(app: AppHandle, project_id: String, path: String, sheet: Option<String>, roles: Vec<Role>, date_order: Option<DateOrder>) -> AppResult<TrialResult> {
    let key = secrets::require_key()?;
    let (services, sample, cfg, url) = {
        let state = app.state::<AppState>();
        let conn = open_project(&state, &project_id)?;
        let services = classify::load_services(&conn)?;
        let p = ingest::load(std::path::Path::new(&path), sheet.as_deref())?;
        let (order, _) = ingest::date_order_for(&p, &roles, date_order)?;
        let (recs, _) = ingest::build_records(&p, &roles, order)?;
        let rules = crate::cause_rules::load(&conn);
        let mut by: Vec<(String, Vec<classify::TrialRow>)> = vec![];
        for r in recs.into_iter().filter(|r| services.contains_key(&r.service)) {
            let item = (r.ticket_no.clone(), format!("{}{}", r.problem_text, rules.context_text(&r.source)), rules.rule_cause(&r.source));
            match by.iter_mut().find(|g| g.0 == r.service) {
                Some(g) => g.1.push(item),
                None => by.push((r.service.clone(), vec![item])),
            }
        }
        // take rows from across the file, not just its first lines
        for g in by.iter_mut() {
            let step = (g.1.len() / 20).max(1);
            g.1 = g.1.iter().step_by(step).cloned().collect();
        }
        if by.is_empty() {
            return Err(AppError::new("no_rows", "ไม่มีแถวของเซอร์วิสที่มีหมวดหมู่ให้ลองจัด"));
        }
        let sample: Vec<classify::TrialSample> = classify::spread(&by, 20).into_iter().map(|(s, (no, t, rule))| (s, no, t, rule)).collect();
        let cfg = job_config(&state, &conn);
        let url = state.settings.lock().chat_url();
        (services, sample, cfg, url)
    };
    let llm = classify::gateway_llm(url, key, cfg.model.clone());
    Ok(classify::trial(&llm, &services, sample, &cfg).await)
}

#[tauri::command]
pub fn get_pref(state: S<'_>, project_id: String, key: String) -> AppResult<Option<String>> {
    crate::db::get_pref(&open_project(&state, &project_id)?, &key)
}

#[tauri::command]
pub fn set_pref(state: S<'_>, project_id: String, key: String, value: String) -> AppResult<()> {
    crate::db::set_pref(&open_project(&state, &project_id)?, &key, &value)
}

// ------------------------------------------------------------------ results (SPEC §8)

#[tauri::command]
pub fn query_results(state: S<'_>, project_id: String, query: crate::results::Query) -> AppResult<crate::results::Page> {
    crate::results::query(&open_project(&state, &project_id)?, &query)
}

#[tauri::command]
pub fn source_columns(state: S<'_>, project_id: String) -> AppResult<Vec<String>> {
    crate::results::source_columns(&open_project(&state, &project_id)?)
}

/// Edit ต้นเหตุ (user | program | unclear) of one or more classified tickets.
#[tauri::command]
pub fn set_cause(state: S<'_>, project_id: String, ticket_ids: Vec<String>, cause: String) -> AppResult<usize> {
    let user = state.settings.lock().user_name.clone();
    crate::results::set_cause(&mut open_project(&state, &project_id)?, &ticket_ids, &cause, &user)
}

/// Names of the extra result columns the tickets have.
#[tauri::command]
pub fn extra_columns(state: S<'_>, project_id: String) -> AppResult<Vec<String>> {
    crate::cause_rules::extra_columns(&open_project(&state, &project_id)?)
}

/// A person sets one extra column of some tickets (empty = back to the rule / AI value).
#[tauri::command]
pub fn set_extra(state: S<'_>, project_id: String, ticket_ids: Vec<String>, name: String, value: String) -> AppResult<usize> {
    crate::cause_rules::set_extra(&mut open_project(&state, &project_id)?, &ticket_ids, &name, &value)
}

/// Edit the category of one or more tickets (same service). Saved as `human` by the user's name.
#[tauri::command]
pub fn set_category(state: S<'_>, project_id: String, ticket_ids: Vec<String>, fields: crate::taxonomy::Values) -> AppResult<usize> {
    let user = state.settings.lock().user_name.clone();
    crate::results::set_category(&mut open_project(&state, &project_id)?, &ticket_ids, &fields, &user)
}

// ------------------------------------------------------------------ summary / pivot (SPEC §9)

use crate::pivot::{self, Charts, Drill, PivotResult, SavedView};

#[tauri::command]
pub fn pivot_query(state: S<'_>, project_id: String, config: pivot::Config) -> AppResult<PivotResult> {
    pivot::pivot(&open_project(&state, &project_id)?, &config)
}

#[tauri::command]
pub fn pivot_drill(state: S<'_>, project_id: String, config: pivot::Config, cell: pivot::Cell, limit: usize) -> AppResult<Drill> {
    pivot::drill(&open_project(&state, &project_id)?, &config, &cell, limit)
}

#[tauri::command]
pub fn pivot_charts(state: S<'_>, project_id: String, from: String, to: String, filters: Vec<pivot::Filter>) -> AppResult<Charts> {
    pivot::charts(&open_project(&state, &project_id)?, &from, &to, &filters)
}

#[tauri::command]
pub fn pivot_values(state: S<'_>, project_id: String, field: String, from: String, to: String) -> AppResult<Vec<String>> {
    pivot::field_values(&open_project(&state, &project_id)?, &field, &from, &to)
}

#[tauri::command]
pub fn list_views(state: S<'_>, project_id: String) -> AppResult<Vec<SavedView>> {
    pivot::list_views(&open_project(&state, &project_id)?)
}

#[tauri::command]
pub fn save_view(state: S<'_>, project_id: String, id: Option<String>, name: String, config: serde_json::Value) -> AppResult<SavedView> {
    pivot::save_view(&open_project(&state, &project_id)?, id.as_deref(), &name, &config)
}

#[tauri::command]
pub fn delete_view(state: S<'_>, project_id: String, id: String) -> AppResult<()> {
    pivot::delete_view(&open_project(&state, &project_id)?, &id)
}

// ------------------------------------------------------------------ export / .incask (SPEC §10)

use crate::export::{self, incask, Scope};

fn project_meta(state: &AppState, project_id: &str) -> AppResult<(String, String)> {
    let p = state.projects.lock().get(project_id)?;
    Ok((p.name, p.color))
}

fn open_export_conn(state: &AppState, project_id: &str) -> AppResult<rusqlite::Connection> {
    if let Some(session) = state.document.lock().as_ref() {
        let conn = session.connect()?;
        if crate::export::docsrc::is_v2(&conn) {
            return Ok(conn);
        }
    }
    open_project(state, project_id)
}

#[tauri::command]
pub fn export_default_name(state: S<'_>, project_id: String, scope: Scope, ext: String) -> AppResult<String> {
    if let Some(session) = state.document.lock().as_ref() {
        let name = session.display_name.strip_suffix(".incask").unwrap_or(&session.display_name).to_string();
        return Ok(export::default_file_name(&name, &scope, &ext));
    }
    let (name, _) = project_meta(&state, &project_id)?;
    Ok(export::default_file_name(&name, &scope, &ext))
}

#[tauri::command]
pub fn export_csv(state: S<'_>, project_id: String, scope: Scope, path: String) -> AppResult<usize> {
    let conn = open_export_conn(&state, &project_id)?;
    if crate::export::docsrc::is_v2(&conn) {
        return crate::export::docsrc::export_csv(&conn, &scope, std::path::Path::new(&path));
    }
    // the source-file columns the user added to the results table
    let src_cols: Vec<String> = crate::db::get_pref(&conn, "results_columns")?
        .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
        .and_then(|v| v.get("srcCols").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    export::csv_export::export(&conn, &scope, &src_cols, std::path::Path::new(&path))
}

#[tauri::command]
pub fn export_incask(app: AppHandle, project_id: String, scope: Scope, path: String) -> AppResult<incask::Manifest> {
    let state = app.state::<AppState>();
    let (name, color) = project_meta(&state, &project_id)?;
    let conn = open_project(&state, &project_id)?;
    incask::export(&conn, &scope, &name, &color, &app.package_info().version.to_string(), std::path::Path::new(&path))
}

/// The report page built from `report/` (bundled resource; `src-tauri/resources` when running from source).
fn report_template(app: &AppHandle) -> AppResult<String> {
    let mut candidates = vec![];
    if let Ok(r) = app.path().resource_dir() {
        candidates.push(r.join("resources").join("report.html"));
        candidates.push(r.join("report.html"));
    }
    candidates.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources").join("report.html"));
    for c in candidates {
        if let Ok(t) = std::fs::read_to_string(&c) {
            if t.contains("id=\"incask-data\"") {
                return Ok(t);
            }
        }
    }
    Err(AppError::new("report", "ไม่พบแม่แบบรายงาน HTML — รัน npm run build:report แล้วลองใหม่"))
}

// ------------------------------------------------------------------ สรุปวิเคราะห์ด้วย AI

#[tauri::command]
pub fn list_insights(state: S<'_>, project_id: String, from: String, to: String) -> AppResult<Vec<crate::insight::Insight>> {
    crate::insight::list(&open_project(&state, &project_id)?, &from, &to)
}

// ------------------------------------------------------------------ เกณฑ์ต้นเหตุ

#[tauri::command]
pub fn get_cause_config(state: S<'_>, project_id: String) -> AppResult<crate::cause_rules::CauseConfig> {
    Ok(crate::cause_rules::load(&open_project(&state, &project_id)?))
}

#[tauri::command]
pub fn save_cause_config(state: S<'_>, project_id: String, config: crate::cause_rules::CauseConfig) -> AppResult<crate::cause_rules::CauseConfig> {
    crate::cause_rules::save(&open_project(&state, &project_id)?, &config)
}

/// Re-decide ต้นเหตุ of the tickets already classified from the saved rules — no AI call.
#[tauri::command]
pub fn apply_cause_rules(state: S<'_>, project_id: String, dry_run: bool) -> AppResult<crate::cause_rules::ApplyResult> {
    crate::cause_rules::apply_existing(&mut open_project(&state, &project_id)?, dry_run)
}

#[tauri::command]
pub fn insight_categories(state: S<'_>, project_id: String, from: String, to: String) -> AppResult<Vec<crate::insight::CatCount>> {
    crate::insight::categories(&open_project(&state, &project_id)?, &from, &to)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InsightProgress {
    project_id: String,
    done: usize,
    total: usize,
}

/// Analyse every category of the period that has tickets (or only `only`; `missing_only` skips the
/// ones already analysed for this period). Emits `insight://progress`; returns when all are done.
#[tauri::command]
pub async fn analyze_categories(app: AppHandle, project_id: String, scope: Scope, only: Option<Vec<crate::insight::CatKey>>, missing_only: bool) -> AppResult<crate::insight::RunResult> {
    let state = app.state::<AppState>();
    let key = secrets::require_key()?;
    let (inputs, cfg, url, team) = {
        let conn = open_project(&state, &project_id)?;
        let mut inputs = crate::insight::gather(&conn, &scope, only.as_deref())?;
        if missing_only {
            let have = crate::insight::list(&conn, &scope.from, &scope.to)?;
            inputs.retain(|i| !have.iter().any(|h| h.service == i.key.service && h.values == i.key.values));
        }
        let team = crate::db::get_pref(&conn, "insight_instructions")?.unwrap_or_default();
        (inputs, job_config(&state, &conn), state.settings.lock().chat_url(), team)
    };
    if inputs.is_empty() {
        return Ok(crate::insight::RunResult::default());
    }
    let conn = Arc::new(parking_lot::Mutex::new(open_project(&state, &project_id)?));
    let model = cfg.model.clone();
    let save_scope = scope.clone();
    let app2 = app.clone();
    let pid = project_id.clone();
    let llm = crate::classify::gateway_llm(url, key, cfg.model.clone());
    Ok(crate::insight::run(
        llm,
        inputs,
        scope,
        cfg.concurrency,
        cfg.backoff_base,
        Arc::new(move |i, a, t| crate::insight::save(&conn.lock(), i, &save_scope, a, &model, t)),
        Arc::new(move |done, total| {
            let _ = app2.emit("insight://progress", InsightProgress { project_id: pid.clone(), done, total });
        }),
        &team,
    )
    .await)
}

/// Excel รายงานวิเคราะห์: rows = categories + Classification, columns = days, week and month totals.
#[tauri::command]
pub fn export_analysis(state: S<'_>, project_id: String, scope: Scope, path: String) -> AppResult<usize> {
    export::analysis::export(&open_export_conn(&state, &project_id)?, &scope, std::path::Path::new(&path))
}

#[tauri::command]
pub fn export_html(app: AppHandle, project_id: String, scope: Scope, path: String) -> AppResult<usize> {
    let state = app.state::<AppState>();
    let conn = open_export_conn(&state, &project_id)?;
    let (name, color) = if crate::export::docsrc::is_v2(&conn) {
        let label = state.document.lock().as_ref().map(|s| s.display_name.clone()).unwrap_or_else(|| "IncAsk".into());
        (label, "#217346".into())
    } else {
        project_meta(&state, &project_id)?
    };
    export::html::export(&conn, &scope, (&name, &color), &report_template(&app)?, std::path::Path::new(&path))
}

/// Show an exported file in Explorer.
#[tauri::command]
pub fn reveal_file(app: AppHandle, path: String) -> AppResult<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().reveal_item_in_dir(&path).map_err(|e| AppError::new("open", format!("เปิดโฟลเดอร์ไม่ได้: {e}")))
}

#[tauri::command]
pub fn inspect_incask(state: S<'_>, path: String, project_id: Option<String>) -> AppResult<incask::Inspect> {
    let target = match project_id {
        Some(id) => Some(open_project(&state, &id)?),
        None => None,
    };
    incask::inspect(std::path::Path::new(&path), target.as_ref())
}

#[tauri::command]
pub fn import_incask(state: S<'_>, path: String, name: Option<String>) -> AppResult<Project> {
    incask::import_new(&mut state.projects.lock(), std::path::Path::new(&path), name.as_deref())
}

#[tauri::command]
pub fn merge_incask(state: S<'_>, project_id: String, path: String, take_theirs: bool) -> AppResult<incask::MergeResult> {
    incask::merge(&mut open_project(&state, &project_id)?, std::path::Path::new(&path), take_theirs)
}

/// A `.incask` the app was started with (double-click in Explorer), handed over once.
#[tauri::command]
pub fn pending_open_file(state: S<'_>) -> Option<String> {
    state.pending_open.lock().take()
}

/// The first `.incask` path among command-line arguments.
pub fn incask_arg<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    args.into_iter().skip(1).find(|a| a.to_lowercase().ends_with(".incask"))
}

// ------------------------------------------------------------------ config backup (SPEC §12)

/// `project_ids` = None → every project.
#[tauri::command]
pub fn export_config(state: S<'_>, project_ids: Option<Vec<String>>, path: String) -> AppResult<usize> {
    crate::config_backup::export(&state.projects.lock(), project_ids.as_deref(), std::path::Path::new(&path))
}

#[tauri::command]
pub fn config_diff(state: S<'_>, path: String) -> AppResult<Vec<crate::config_backup::ProjectDiff>> {
    let file = crate::config_backup::read(std::path::Path::new(&path))?;
    crate::config_backup::diff(&state.projects.lock(), &file)
}

#[tauri::command]
pub fn config_apply(state: S<'_>, path: String) -> AppResult<Vec<crate::config_backup::ProjectDiff>> {
    let file = crate::config_backup::read(std::path::Path::new(&path))?;
    crate::config_backup::apply(&mut state.projects.lock(), &file)
}

// ------------------------------------------------------------------ v2 document / file session

#[tauri::command]
pub fn file_session(state: S<'_>) -> Option<crate::document::FileSessionDto> {
    state.document.lock().as_ref().map(|s| s.dto())
}

#[tauri::command]
pub fn file_new(state: S<'_>, path: Option<String>) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    if doc.is_some() {
        return Err(AppError::new("session_open", "มีไฟล์เปิดอยู่แล้ว — ปิดไฟล์นี้ก่อน"));
    }
    let dto = match path.filter(|p| !p.trim().is_empty()) {
        None => crate::document::session::new_document(&mut doc)?,
        Some(raw) => {
            let path = std::path::PathBuf::from(raw);
            if path.exists() {
                return Err(AppError::new("file_exists", "มีไฟล์นี้อยู่แล้ว"));
            }
            crate::document::session::new_document(&mut doc)?;
            match crate::document::session::save_document_as(&mut doc, &path) {
                Ok(dto) => dto,
                Err(e) => {
                    let _ = crate::document::session::close_internal(&mut doc, false);
                    return Err(e);
                }
            }
        }
    };
    *state.settings.lock() = Settings::load();
    Ok(dto)
}

#[tauri::command]
pub fn file_open(state: S<'_>, path: String) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    let dto = crate::document::session::open_document(&mut doc, std::path::Path::new(&path))?;
    *state.settings.lock() = Settings::load();
    Ok(dto)
}

#[tauri::command]
pub fn file_save(state: S<'_>) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    let dto = crate::document::session::save_document(&mut doc)?;
    *state.settings.lock() = Settings::load();
    Ok(dto)
}

#[tauri::command]
pub fn file_save_as(state: S<'_>, path: String) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    let dto = crate::document::session::save_document_as(&mut doc, std::path::Path::new(&path))?;
    *state.settings.lock() = Settings::load();
    Ok(dto)
}

#[tauri::command]
pub fn file_close(state: S<'_>, save: bool) -> AppResult<()> {
    let mut doc = state.document.lock();
    crate::document::session::close_internal(&mut doc, save)?;
    *state.settings.lock() = Settings::load();
    Ok(())
}

#[tauri::command]
pub fn file_mark_dirty(state: S<'_>) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    crate::document::session::mark_dirty(&mut doc)
}

#[tauri::command]
pub fn list_recent_files(state: S<'_>) -> Vec<config::RecentFile> {
    state.settings.lock().recent_files.clone()
}

#[tauri::command]
pub fn remove_recent_file(state: S<'_>, path: String) -> AppResult<Vec<config::RecentFile>> {
    let mut s = state.settings.lock();
    s.recent_files.retain(|r| !r.path.replace('/', "\\").eq_ignore_ascii_case(&path.replace('/', "\\")));
    s.save()?;
    Ok(s.recent_files.clone())
}

#[tauri::command]
pub fn list_recoverable(state: S<'_>) -> AppResult<Vec<crate::document::RecoverableDto>> {
    let doc = state.document.lock();
    let skip = doc.as_ref().map(crate::document::session::session_recovery_id);
    crate::document::session::list_recoverable(skip.as_deref())
}

#[tauri::command]
pub fn recover_file(state: S<'_>, id: String) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    crate::document::session::recover_file(&mut doc, &id)
}

#[tauri::command]
pub fn discard_recovery(state: S<'_>, id: String) -> AppResult<()> {
    let doc = state.document.lock();
    if doc.as_ref().map(crate::document::session::session_recovery_id).as_deref() == Some(id.as_str()) {
        return Err(AppError::new("in_use", "ไฟล์นี้กำลังเปิดอยู่"));
    }
    drop(doc);
    crate::document::session::discard_recovery(&id)
}

#[tauri::command]
pub fn get_ui_state(path: String) -> AppResult<Option<serde_json::Value>> {
    crate::document::session::get_ui_state(std::path::Path::new(&path))
}

#[tauri::command]
pub fn set_ui_state(path: String, state_json: serde_json::Value) -> AppResult<()> {
    crate::document::session::set_ui_state(std::path::Path::new(&path), &state_json)
}

#[tauri::command]
pub fn file_lock_heartbeat(state: S<'_>) -> AppResult<Option<crate::document::FileSessionDto>> {
    let mut doc = state.document.lock();
    crate::document::session::heartbeat(&mut doc)
}

// ------------------------------------------------------------------ v2 model (SPEC_v2 §2, §4.1)

#[tauri::command]
pub fn list_tables(state: S<'_>) -> AppResult<Vec<crate::document::model::DocTable>> {
    let doc = state.document.lock();
    crate::document::session::read_document(&doc, |conn| {
        let mut tables = crate::document::model::list_tables(conn)?;
        for table in &mut tables {
            if let Ok(flags) = crate::document::analysis::flags(conn, table) {
                table.pending_rows = flags.pending_rows;
            }
        }
        Ok(tables)
    })
}

#[tauri::command]
pub fn describe_table(state: S<'_>, table_id: String) -> AppResult<crate::document::model::TableDescription> {
    let doc = state.document.lock();
    crate::document::session::read_document(&doc, |conn| crate::document::model::describe_table(conn, &table_id))
}

#[tauri::command]
pub fn preview_table_file(state: S<'_>, path: String, sheet: Option<String>) -> AppResult<crate::document::model::TableFilePreview> {
    let parsed = crate::ingest::load(std::path::Path::new(&path), sheet.as_deref())?;
    let doc = state.document.lock();
    crate::document::session::read_document(&doc, |conn| crate::document::model::preview_parsed(conn, &parsed))
}

#[tauri::command]
pub fn import_table(state: S<'_>, spec: crate::document::model::ImportTableSpec) -> AppResult<crate::document::model::SavedBatch> {
    let parsed = crate::ingest::load(std::path::Path::new(&spec.path), spec.sheet.as_deref())?;
    let mut doc = state.document.lock();
    let (batch, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::import_parsed(conn, &spec, &parsed)
    })?;
    Ok(crate::document::model::SavedBatch { batch, session })
}

#[tauri::command]
pub fn append_rows(
    state: S<'_>,
    table_id: String,
    path: String,
    sheet: Option<String>,
) -> AppResult<crate::document::model::SavedBatch> {
    let parsed = crate::ingest::load(std::path::Path::new(&path), sheet.as_deref())?;
    let mut doc = state.document.lock();
    let (batch, session) = crate::document::session::write_document(&mut doc, |conn| {
        let batch = crate::document::model::append_parsed(conn, &table_id, &parsed)?;
        crate::document::analysis::note_taxonomy_changed(conn, &table_id)?;
        Ok(batch)
    })?;
    Ok(crate::document::model::SavedBatch { batch, session })
}

#[tauri::command]
pub fn rename_table(state: S<'_>, table_id: String, name: String) -> AppResult<crate::document::model::SavedTable> {
    let mut doc = state.document.lock();
    let (table, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::rename_table(conn, &table_id, &name)
    })?;
    Ok(crate::document::model::SavedTable { table, session })
}

#[tauri::command]
pub fn delete_table(state: S<'_>, table_id: String) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    let (_, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::delete_table(conn, &table_id)
    })?;
    Ok(session)
}

#[tauri::command]
pub fn set_key_column(state: S<'_>, table_id: String, column: Option<String>) -> AppResult<crate::document::model::SavedTable> {
    let mut doc = state.document.lock();
    let (table, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::set_key_column(conn, &table_id, column.as_deref())
    })?;
    Ok(crate::document::model::SavedTable { table, session })
}

#[tauri::command]
pub fn set_table_box(
    state: S<'_>,
    table_id: String,
    x: f64,
    y: f64,
    collapsed: bool,
) -> AppResult<crate::document::model::SavedTable> {
    let mut doc = state.document.lock();
    let (table, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::set_table_box(conn, &table_id, x, y, collapsed)
    })?;
    Ok(crate::document::model::SavedTable { table, session })
}

fn doc_read<T>(state: &AppState, f: impl FnOnce(&rusqlite::Connection) -> AppResult<T>) -> AppResult<T> {
    let doc = state.document.lock();
    crate::document::session::read_document(&doc, f)
}

fn doc_write<T>(state: &AppState, f: impl FnOnce(&rusqlite::Connection) -> AppResult<T>) -> AppResult<T> {
    let mut doc = state.document.lock();
    Ok(crate::document::session::write_document(&mut doc, f)?.0)
}

#[tauri::command]
pub fn list_relationships(state: S<'_>) -> AppResult<Vec<crate::document::model::RelationshipDto>> {
    doc_read(&state, crate::document::model::list_relationships)
}

#[tauri::command]
pub fn create_relationship(
    state: S<'_>,
    from_table: String,
    from_col: String,
    to_table: String,
    to_col: String,
) -> AppResult<crate::document::model::SavedRelationship> {
    let mut doc = state.document.lock();
    let (relationship, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::create_relationship(conn, &from_table, &from_col, &to_table, &to_col)
    })?;
    Ok(crate::document::model::SavedRelationship { relationship, session })
}

#[tauri::command]
pub fn update_relationship(
    state: S<'_>,
    id: String,
    cardinality: Option<String>,
    active: Option<bool>,
) -> AppResult<crate::document::model::SavedRelationship> {
    let mut doc = state.document.lock();
    let (relationship, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::update_relationship(conn, &id, cardinality.as_deref(), active)
    })?;
    Ok(crate::document::model::SavedRelationship { relationship, session })
}

#[tauri::command]
pub fn delete_relationship(state: S<'_>, id: String) -> AppResult<crate::document::FileSessionDto> {
    let mut doc = state.document.lock();
    let (_, session) = crate::document::session::write_document(&mut doc, |conn| {
        crate::document::model::delete_relationship(conn, &id)
    })?;
    Ok(session)
}

#[tauri::command]
pub fn list_doc_tables(state: S<'_>) -> AppResult<Vec<crate::document::tables::DocTableSummary>> {
    doc_read(&state, crate::document::tables::list_doc_tables)
}

#[tauri::command]
pub fn describe_doc_table(state: S<'_>, table_id: String) -> AppResult<crate::document::tables::DocTableDescribe> {
    doc_read(&state, |c| crate::document::tables::describe_doc_table(c, &table_id))
}

#[tauri::command]
pub fn import_doc_table(state: S<'_>, path: String, sheet: Option<String>) -> AppResult<crate::document::tables::DocTableImportResult> {
    let sheet = sheet.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.to_string());
    doc_write(&state, |c| crate::document::tables::import_doc_table(c, std::path::Path::new(&path), sheet.as_deref()))
}

#[tauri::command]
pub fn export_doc_table_csv(state: S<'_>, query: crate::document::tables::DocTableQuery, path: String) -> AppResult<usize> {
    doc_read(&state, |c| crate::document::tables::export_doc_table_csv(c, &query, std::path::Path::new(&path)))
}

#[tauri::command]
pub fn query_doc_table(state: S<'_>, query: crate::document::tables::DocTableQuery) -> AppResult<crate::document::tables::DocTablePage> {
    doc_read(&state, |c| crate::document::tables::query_doc_table(c, &query))
}

#[tauri::command]
pub fn rename_doc_table(state: S<'_>, table_id: String, name: String) -> AppResult<crate::document::tables::DocTableSummary> {
    doc_write(&state, |c| crate::document::tables::rename_doc_table(c, &table_id, &name))
}

#[tauri::command]
pub fn delete_doc_table(state: S<'_>, table_id: String) -> AppResult<()> {
    doc_write(&state, |c| crate::document::tables::delete_doc_table(c, &table_id))
}

#[tauri::command]
pub fn set_doc_key_column(state: S<'_>, table_id: String, column: Option<String>) -> AppResult<crate::document::tables::DocTableSummary> {
    doc_write(&state, |c| crate::document::tables::set_doc_key_column(c, &table_id, column.as_deref()))
}

#[tauri::command]
pub fn move_doc_table(state: S<'_>, table_id: String, x: f64, y: f64, collapsed: bool) -> AppResult<crate::document::tables::DocTableSummary> {
    doc_write(&state, |c| crate::document::tables::move_doc_table(c, &table_id, x, y, collapsed))
}

#[tauri::command]
pub fn list_report_pages(state: S<'_>) -> AppResult<Vec<crate::document::report::ReportPage>> {
    doc_read(&state, crate::document::report::list_pages)
}

#[tauri::command]
pub fn create_report_page(state: S<'_>, name: String) -> AppResult<crate::document::report::ReportPage> {
    doc_write(&state, |c| crate::document::report::create_page(c, &name))
}

#[tauri::command]
pub fn list_visuals(state: S<'_>, page_id: String) -> AppResult<Vec<crate::document::report::ReportVisual>> {
    doc_read(&state, |c| crate::document::report::list_visuals(c, &page_id))
}

#[tauri::command]
pub fn create_visual(state: S<'_>, input: crate::document::report::ReportVisualInput) -> AppResult<crate::document::report::ReportVisual> {
    doc_write(&state, |c| crate::document::report::create_visual(c, &input))
}

#[tauri::command]
pub fn update_visual(state: S<'_>, id: String, patch: crate::document::report::ReportVisualPatch) -> AppResult<crate::document::report::ReportVisual> {
    doc_write(&state, |c| crate::document::report::update_visual(c, &id, &patch))
}

#[tauri::command]
pub fn delete_visual(state: S<'_>, id: String) -> AppResult<()> {
    doc_write(&state, |c| crate::document::report::delete_visual(c, &id))
}

#[tauri::command]
pub fn pivot_query_v2(state: S<'_>, query: crate::document::report::PivotQueryV2) -> AppResult<crate::document::report::PivotV2Result> {
    doc_read(&state, |c| crate::document::report::pivot_query_v2(c, &query))
}

static ANALYSIS_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ANALYSIS_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct RunningGuard;
impl Drop for RunningGuard {
    fn drop(&mut self) {
        ANALYSIS_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Write to the open document only if it is still the one the run started on.
fn doc_write_on<T>(state: &AppState, work: &std::path::Path, f: impl FnOnce(&rusqlite::Connection) -> AppResult<T>) -> AppResult<T> {
    let mut doc = state.document.lock();
    if doc.as_ref().map(|s| s.work_path.as_path()) != Some(work) {
        return Err(AppError::new("session_changed", "ไฟล์ถูกปิดหรือเปลี่ยนระหว่างจัดหมวด งานหยุดแล้ว"));
    }
    Ok(crate::document::session::write_document(&mut doc, f)?.0)
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisRunOutcome {
    #[serde(flatten)]
    pub progress: crate::document::analysis::AnalysisRunProgress,
    /// the file was saved automatically after the run (it had no other unsaved edits)
    pub saved: bool,
    pub session: Option<crate::document::FileSessionDto>,
}

/// Classify an analysis table (SPEC_v2 §4.2). With a Gateway key: real model, batches of one
/// group, `concurrency` in flight, each batch committed to the working copy as it arrives, progress
/// on `analysis://progress`. The document lock is never held while waiting for the Gateway.
/// Without a key: the local matcher. Paid results are written to the real file at the end when the
/// file had no other unsaved edits; otherwise the file stays "ยังไม่ได้บันทึก".
#[tauri::command]
pub async fn run_analysis(app: AppHandle, table_id: String, new_rows_only: bool) -> AppResult<AnalysisRunOutcome> {
    let out = run_analysis_inner(app.clone(), table_id, new_rows_only).await;
    if let Err(e) = &out {
        // errors before / outside the batches (no key run, missing column, busy …) also reach the bar
        let _ = app.emit(
            "analysis://progress",
            crate::document::analysis::AnalysisRunProgress { run_id: String::new(), status: "failed".into(), done: 0, total: 0, message: Some(e.message.clone()) },
        );
    }
    out
}

async fn run_analysis_inner(app: AppHandle, table_id: String, new_rows_only: bool) -> AppResult<AnalysisRunOutcome> {
    use crate::document::analysis as an;
    use std::sync::atomic::Ordering;
    let state = app.state::<AppState>();
    let key = crate::secrets::get_key()?.filter(|k| !k.trim().is_empty());
    let Some(key) = key else {
        let progress = doc_write(&state, |c| an::run_requested(c, &table_id, new_rows_only, ""))?;
        let session = state.document.lock().as_ref().map(|s| s.dto());
        return Ok(AnalysisRunOutcome { progress, saved: false, session });
    };
    if ANALYSIS_RUNNING.swap(true, Ordering::SeqCst) {
        return Err(AppError::new("busy", "กำลังจัดหมวดอยู่ รอให้งานเดิมจบก่อน"));
    }
    let _guard = RunningGuard;
    ANALYSIS_CANCEL.store(false, Ordering::SeqCst);
    let (model, url, batch_size, concurrency) = {
        let s = state.settings.lock();
        (s.model.clone(), s.chat_url(), s.batch_size.max(1) as usize, s.concurrency.clamp(1, 16) as usize)
    };
    let (work, was_dirty, has_path) = {
        let doc = state.document.lock();
        let s = doc.as_ref().ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
        (s.work_path.clone(), s.dirty, s.path.is_some())
    };
    let ids = doc_write_on(&state, &work, |c| an::requested_ids(c, &table_id))?;
    let llm = crate::classify::gateway_llm(url, key, model.clone());
    let base = std::time::Duration::from_secs(2);
    let mut sum = an::AnalysisRunProgress { run_id: String::new(), status: "done".into(), done: 0, total: 0, message: None };
    let mut messages: Vec<String> = Vec::new();
    let emit = |p: &an::AnalysisRunProgress| {
        let _ = app.emit("analysis://progress", p.clone());
    };
    'tables: for id in &ids {
        let (plan, ctx, todo, mut stats) = doc_write_on(&state, &work, |c| {
            let plan = an::prepare_run(c, id, new_rows_only, &model)?;
            let (hits, todo) = an::cached_results(c, &plan, true)?;
            let ctx = an::llm_context(c, &plan)?;
            let mut stats = an::RunStats::default();
            an::write_results(c, &plan, &hits, &mut stats)?;
            Ok((plan, ctx, todo, stats))
        })?;
        sum.total += plan.items.len() as i64;
        sum.run_id = plan.run_id.clone();
        let base_done = sum.done;
        let report = |stats: &an::RunStats, sum: &an::AnalysisRunProgress| {
            emit(&an::AnalysisRunProgress {
                run_id: plan.run_id.clone(),
                status: "running".into(),
                done: base_done + stats.done,
                total: sum.total,
                message: None,
            })
        };
        report(&stats, &sum);
        let ctx = std::sync::Arc::new(ctx);
        let mut queue = an::make_batches(&plan, &todo, batch_size).into_iter();
        let mut set = tokio::task::JoinSet::new();
        let mut status = "done";
        loop {
            while set.len() < concurrency && !ANALYSIS_CANCEL.load(Ordering::SeqCst) {
                let Some(job) = queue.next() else { break };
                let (ctx, llm) = (ctx.clone(), llm.clone());
                set.spawn(async move { an::ask_batch(&ctx, &llm, &job, base).await });
            }
            let Some(joined) = set.join_next().await else { break };
            let outcome = joined.map_err(|e| AppError::new("join", e.to_string())).and_then(|r| r);
            match outcome {
                Ok(b) => {
                    stats.tokens_in += b.tokens_in;
                    stats.tokens_out += b.tokens_out;
                    if let Some(c) = b.cost {
                        *stats.cost.get_or_insert(0.0) += c;
                    }
                    if let Err(e) = doc_write_on(&state, &work, |c| an::write_results(c, &plan, &b.results, &mut stats)) {
                        set.abort_all();
                        sum.status = "failed".into();
                        messages.push(e.message.clone());
                        break 'tables;
                    }
                    report(&stats, &sum);
                }
                Err(e) => {
                    set.abort_all();
                    status = "failed";
                    messages.push(format!("เรียก AI ไม่สำเร็จ: {}", e.message));
                    break;
                }
            }
            if ANALYSIS_CANCEL.load(Ordering::SeqCst) && status == "done" {
                status = "cancelled";
            }
        }
        if status == "cancelled" {
            // let batches already sent finish; their answers are paid for
            while let Some(joined) = set.join_next().await {
                if let Ok(Ok(b)) = joined {
                    stats.tokens_in += b.tokens_in;
                    stats.tokens_out += b.tokens_out;
                    let _ = doc_write_on(&state, &work, |c| an::write_results(c, &plan, &b.results, &mut stats));
                }
            }
        }
        let p = doc_write_on(&state, &work, |c| an::finish_run(c, &plan, &stats, status))?;
        sum.done += p.done;
        if let Some(m) = p.message {
            messages.push(m);
        }
        if status != "done" {
            sum.status = status.into();
            break;
        }
    }
    sum.message = Some(messages.join(" · "));
    let mut saved = false;
    if !was_dirty && has_path && sum.done > 0 {
        let mut doc = state.document.lock();
        if doc.as_ref().map(|s| s.work_path.as_path()) == Some(work.as_path()) {
            saved = crate::document::session::save_document(&mut doc).is_ok();
        }
    }
    let session = state.document.lock().as_ref().map(|s| s.dto());
    emit(&sum);
    Ok(AnalysisRunOutcome { progress: sum, saved, session })
}

#[tauri::command]
pub fn analysis_draft(state: S<'_>, table_id: Option<String>, source: Option<String>) -> AppResult<crate::document::analysis::AnalysisDraft> {
    doc_read(&state, |c| crate::document::analysis::analysis_draft(c, table_id.as_deref(), source.as_deref()))
}

#[tauri::command]
pub fn save_analysis(state: S<'_>, table_id: Option<String>, name: String, def: serde_json::Value, instruction: String) -> AppResult<String> {
    doc_write(&state, |c| crate::document::analysis::save_analysis(c, table_id.as_deref(), &name, &def, &instruction))
}

#[tauri::command]
pub fn cancel_analysis() {
    ANALYSIS_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatIn {
    pub role: String,
    #[serde(default)]
    pub text: String,
}

#[tauri::command]
pub async fn model_chat(app: AppHandle, message: String, history: Option<Vec<ChatIn>>) -> AppResult<crate::document::agent::DocChatResult> {
    let _ = history;
    doc_chat(app, "model", message).await
}

#[tauri::command]
pub async fn report_chat(app: AppHandle, message: String, history: Option<Vec<ChatIn>>) -> AppResult<crate::document::agent::DocChatResult> {
    let _ = history;
    doc_chat(app, "report", message).await
}

async fn doc_chat(app: AppHandle, scope: &str, message: String) -> AppResult<crate::document::agent::DocChatResult> {
    let state = app.state::<AppState>();
    let (model, url) = {
        let s = state.settings.lock();
        (s.chat_model.clone(), s.chat_url())
    };
    let key = crate::secrets::get_key()?.filter(|k| !k.trim().is_empty());
    let Some(key) = key else {
        return doc_write(&state, |c| crate::document::agent::chat_turn(c, scope, &message, &model));
    };
    let scope = scope.to_string();
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| AppError::new("runtime", e.to_string()))?;
        doc_write(&state, |c| rt.block_on(crate::document::agent::chat_turn_llm(c, &scope, &message, &model, &url, &key)))
    })
    .await
    .map_err(|e| AppError::new("join", e.to_string()))?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResponse {
    pub result: Option<serde_json::Value>,
    pub confirm: Option<crate::document::agent::ChatConfirmCard>,
}

#[tauri::command]
pub fn execute_doc_tool(state: S<'_>, scope: String, name: String, args: serde_json::Value, confirmed: bool) -> AppResult<ToolResponse> {
    if crate::document::agent::is_costly(&name) && !confirmed {
        let confirm = doc_read(&state, |c| crate::document::agent::confirm_card(c, &name, &args))?;
        return Ok(ToolResponse { result: None, confirm: Some(confirm) });
    }
    let result = doc_write(&state, |c| match crate::document::agent::execute_tool(c, &scope, &name, &args, true)? {
        crate::document::agent::ToolOutput::Done(v) => Ok(v),
        crate::document::agent::ToolOutput::Confirm(_) => Err(AppError::new("need_confirm", "คำสั่งนี้ต้องยืนยันก่อน")),
    })?;
    Ok(ToolResponse { result: Some(result), confirm: None })
}

#[tauri::command]
pub fn agent_tool_definitions(scope: String) -> AppResult<serde_json::Value> {
    crate::document::agent::tool_definitions(&scope)
}

#[tauri::command]
pub fn import_legacy_project(state: S<'_>, project_id: Option<String>, path: Option<String>, dest: String) -> AppResult<crate::document::migrate_v06::LegacyImportResult> {
    let src = if let Some(id) = project_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let reg = state.projects.lock();
        let p = reg.db_path(id)?;
        if !p.is_file() {
            return Err(AppError::new("not_found", "ไม่พบโปรเจกต์เก่า"));
        }
        p
    } else if let Some(path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        std::path::PathBuf::from(path)
    } else {
        return Err(AppError::new("bad_path", "ระบุโปรเจกต์เก่าหรือไฟล์ต้นทาง"));
    };
    let dest_path = std::path::PathBuf::from(&dest);
    let version = env!("CARGO_PKG_VERSION");
    let result = crate::document::migrate_v06::convert(&src, &dest_path, version)?;
    if state.document.lock().is_none() {
        let mut doc = state.document.lock();
        if doc.is_none() {
            let _ = crate::document::session::open_document(&mut doc, &dest_path)?;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_settings_cannot_change_gateway_url_or_test_result() {
        let cur = Settings {
            gateway_url: "https://gw.example".into(),
            last_test_at: Some(1),
            last_test_ok: Some(true),
            last_test_model: Some("godev1".into()),
            ..Settings::default()
        };
        let incoming = Settings {
            gateway_url: "https://evil.example".into(),
            last_test_ok: Some(false),
            theme: "dark".into(),
            ..cur.clone()
        };
        let s = merge_settings(&cur, incoming);
        assert_eq!(s.gateway_url, "https://gw.example");
        assert_eq!(s.last_test_ok, Some(true));
        assert_eq!(s.theme, "dark");
    }

    #[test]
    fn changing_the_model_clears_the_last_test() {
        let cur = Settings { model: "godev1".into(), last_test_at: Some(1), last_test_ok: Some(true), last_test_model: Some("godev1".into()), ..Settings::default() };
        let s = merge_settings(&cur, Settings { model: "gothink1".into(), ..cur.clone() });
        assert_eq!(s.model, "gothink1");
        assert_eq!((s.last_test_at, s.last_test_ok), (None, None));
    }

    #[test]
    fn saving_the_model_that_was_just_tested_keeps_the_result() {
        // setup tests gothink1 while app.json still says godev1, then saves gothink1
        let cur = Settings { model: "godev1".into(), last_test_at: Some(5), last_test_ok: Some(true), last_test_model: Some("gothink1".into()), ..Settings::default() };
        let s = merge_settings(&cur, Settings { model: "gothink1".into(), ..cur.clone() });
        assert_eq!((s.last_test_at, s.last_test_ok), (Some(5), Some(true)));
    }

    #[test]
    fn save_settings_keeps_recent_files_and_blank_chat_model() {
        let cur = Settings {
            chat_model: "gothink1".into(),
            recent_files: vec![config::RecentFile {
                path: r"C:\work\a.incask".into(),
                name: "a.incask".into(),
                table_count: 2,
                modified_at: 10,
            }],
            ..Settings::default()
        };
        let incoming = Settings {
            chat_model: "  ".into(),
            recent_files: Vec::new(),
            theme: "dark".into(),
            ..cur.clone()
        };
        let s = merge_settings(&cur, incoming);
        assert_eq!(s.recent_files.len(), 1);
        assert_eq!(s.recent_files[0].path, r"C:\work\a.incask");
        assert_eq!(s.chat_model, "gothink1");
        assert_eq!(s.theme, "dark");

        let named = merge_settings(&s, Settings { chat_model: "godev2".into(), ..s.clone() });
        assert_eq!(named.chat_model, "godev2");
        assert_eq!(named.recent_files.len(), 1);
    }
}
