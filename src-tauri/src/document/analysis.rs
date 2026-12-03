//! Analysis tables on a v2 document (SPEC_v2 §4.2).
//! A run writes result rows with `_source` and the classify cache-key idea
//! (instruction + taxonomy version + model + normalized text). With a Gateway key the command
//! layer drives `ask_batch` (real model, v0.6 prompt + parser); without one, `run_one` uses the
//! local word-overlap matcher.

use super::model::{self, DocTable};
use super::schema;
use crate::classify::cache::normalize;
use crate::classify::prompt::Cat;
use crate::errors::{AppError, AppResult};
use crate::results::Row;
use crate::taxonomy::Values;
use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

const SOURCE_COL: &str = "_source";
const LOCAL_NOTE: &str = "local";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaxonomyDef {
    #[serde(default, alias = "table")]
    pub table: String,
    #[serde(default, alias = "groupBySource", rename = "group_by_source")]
    pub group_by_source: Option<String>,
    #[serde(default, alias = "groupByTaxonomy", rename = "group_by_taxonomy")]
    pub group_by_taxonomy: Option<String>,
    #[serde(default)]
    pub levels: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub examples: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtraAi {
    pub name: String,
    #[serde(default)]
    pub instruction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisDef {
    #[serde(alias = "sourceTable", rename = "source_table")]
    pub source_table: String,
    #[serde(default, alias = "textColumns", rename = "text_columns")]
    pub text_columns: Vec<String>,
    #[serde(default)]
    pub taxonomy: Option<TaxonomyDef>,
    #[serde(default, alias = "outputColumns", rename = "output_columns")]
    pub output_columns: Vec<String>,
    #[serde(default, alias = "carryColumns", rename = "carry_columns")]
    pub carry_columns: Vec<String>,
    #[serde(default, alias = "extraAiColumns", rename = "extra_ai_columns")]
    pub extra_ai_columns: Vec<ExtraAi>,
    #[serde(default = "default_low", alias = "lowConfidence", rename = "low_confidence")]
    pub low_confidence: f64,
}

fn default_low() -> f64 {
    0.7
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisRunProgress {
    pub run_id: String,
    pub status: String,
    pub done: i64,
    pub total: i64,
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AnalysisFlags {
    pub pending_rows: i64,
    pub taxonomy_stale: bool,
}

#[derive(Debug, Clone)]
pub struct SeedRow {
    pub src_row: i64,
    pub values: BTreeMap<String, String>,
    pub confidence: Option<f64>,
    pub reason: String,
    pub source: String,
    pub ai_fields_json: Option<String>,
}

struct Stored {
    table_id: String,
    def: AnalysisDef,
    instruction: String,
    taxonomy_version: i64,
}

struct TaxHit {
    levels: Vec<String>,
    /// every column of this taxonomy row (outputs copy any of them)
    cells: BTreeMap<String, String>,
    blob: String,
    group: String,
    description: String,
    examples: String,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn clean_name(name: &str) -> AppResult<String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return Err(AppError::new("bad_name", "ใส่ชื่อตารางก่อน"));
    }
    if n.chars().count() > 80 {
        return Err(AppError::new("bad_name", "ชื่อตารางยาวได้ไม่เกิน 80 ตัวอักษร"));
    }
    Ok(n)
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn cache_key(instruction: &str, taxonomy_version: i64, model: &str, text: &str) -> String {
    let raw = format!("{instruction}\n{taxonomy_version}\n{model}\n{}", normalize(text));
    hex::encode(Sha256::digest(raw.as_bytes()))
}

fn system_col(name: &str) -> bool {
    matches!(
        name,
        "_row" | "_import_id" | "_src_row" | "_confidence" | "_reason" | "_source" | "_ai_fields_json" | "_updated_at"
    )
}

fn parse_def(raw: &str) -> AppResult<AnalysisDef> {
    let mut def: AnalysisDef = serde_json::from_str(raw)?;
    if !(0.0..=1.0).contains(&def.low_confidence) || !def.low_confidence.is_finite() {
        def.low_confidence = default_low();
    }
    def.text_columns.retain(|c| !c.trim().is_empty());
    def.output_columns.retain(|c| !c.trim().is_empty() && !system_col(c));
    def.carry_columns.retain(|c| !c.trim().is_empty() && !system_col(c));
    Ok(def)
}

fn load_stored(conn: &Connection, table_id: &str) -> AppResult<Stored> {
    let row: Option<(String, String, Option<i64>)> = conn
        .query_row(
            "SELECT def_json, instruction, taxonomy_version FROM analyses WHERE table_id = ?1",
            [table_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((def_json, instruction, ver)) = row else {
        return Err(AppError::new("not_analysis", "ตารางนี้ไม่ใช่ตาราง Analysis"));
    };
    Ok(Stored {
        table_id: table_id.to_string(),
        def: parse_def(&def_json)?,
        instruction,
        taxonomy_version: ver.unwrap_or(1),
    })
}

/// Columns on the physical analysis table and on the model canvas (carry + AI outputs).
fn physical_columns(def: &AnalysisDef) -> Vec<String> {
    let mut out = Vec::new();
    for name in def
        .carry_columns
        .iter()
        .chain(def.output_columns.iter())
        .chain(def.extra_ai_columns.iter().map(|e| &e.name))
    {
        let name = name.trim();
        if name.is_empty() || system_col(name) || out.iter().any(|c| c == name) {
            continue;
        }
        out.push(name.to_string());
    }
    out
}

fn schema_columns(def: &AnalysisDef) -> Vec<String> {
    physical_columns(def)
}

fn has_ai_outputs(def: &AnalysisDef) -> bool {
    def.output_columns.iter().any(|c| !c.trim().is_empty() && !system_col(c))
        || def.extra_ai_columns.iter().any(|e| !e.name.trim().is_empty() && !system_col(&e.name))
}

fn require_cols(table: &DocTable, names: &[String], what: &str) -> AppResult<()> {
    for n in names {
        if !table.columns.iter().any(|c| c.name == *n) {
            return Err(AppError::new("no_column", format!("ไม่พบคอลัมน์ {n} ใน{what}")));
        }
    }
    Ok(())
}

fn new_table_id(conn: &Connection) -> AppResult<String> {
    for _ in 0..8 {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM tables WHERE id = ?1", [&id], |r| r.get(0))?;
        if n == 0 {
            return Ok(id);
        }
    }
    Err(AppError::new("bad_id", "สร้างรหัสตารางไม่ได้"))
}

fn create_physical(conn: &Connection, id: &str, columns: &[String]) -> AppResult<()> {
    let phys = model::quote_ident(&model::physical_name(id)?);
    let mut sql = format!(
        "CREATE TABLE {phys} (_row INTEGER PRIMARY KEY, _import_id TEXT, _src_row INTEGER, _confidence REAL, _reason TEXT, _source TEXT, _ai_fields_json TEXT, _updated_at TEXT"
    );
    for c in columns {
        if system_col(c) {
            continue;
        }
        sql.push_str(", ");
        sql.push_str(&model::quote_ident(c));
        sql.push_str(" TEXT");
    }
    sql.push(')');
    conn.execute(&sql, [])?;
    let idx = model::quote_ident(&format!("ix_{id}_src"));
    conn.execute(&format!("CREATE INDEX {idx} ON {phys} (_src_row)"), [])?;
    Ok(())
}

fn canonical_def(conn: &Connection, raw: &Value) -> AppResult<(AnalysisDef, String)> {
    let def: AnalysisDef = serde_json::from_value(raw.clone())?;
    let mut def = parse_def(&serde_json::to_string(&def)?)?;
    let source = model::find_table(conn, &def.source_table)?;
    if source.kind == "analysis" {
        return Err(AppError::new("bad_source", "ตารางต้นทางต้องไม่ใช่ตาราง Analysis"));
    }
    def.source_table = source.id.clone();
    if def.text_columns.is_empty() {
        def.text_columns = source
            .columns
            .iter()
            .filter(|c| c.col_type == "text" && c.name != source.key_column.as_deref().unwrap_or(""))
            .take(2)
            .map(|c| c.name.clone())
            .collect();
    }
    require_cols(&source, &def.text_columns, "ตารางต้นทาง")?;
    require_cols(&source, &def.carry_columns, "ตารางต้นทาง")?;
    if let Some(tax) = def.taxonomy.as_mut() {
        if !tax.table.trim().is_empty() {
            let t = model::find_table(conn, &tax.table)?;
            tax.table = t.id.clone();
            if tax.levels.is_empty() {
                tax.levels = t
                    .columns
                    .iter()
                    .map(|c| c.name.clone())
                    .filter(|n| !matches!(n.as_str(), "คำอธิบาย" | "ตัวอย่าง" | "เซอร์วิส" | "ต้นเหตุ" | SOURCE_COL))
                    .collect();
            }
            require_cols(&t, &tax.levels, "ตารางหมวดหมู่")?;
            if let Some(g) = tax.group_by_taxonomy.clone() {
                require_cols(&t, &[g], "ตารางหมวดหมู่")?;
            }
            if let Some(g) = tax.group_by_source.clone() {
                require_cols(&source, &[g], "ตารางต้นทาง")?;
            }
        }
    }
    if def.output_columns.is_empty() {
        let tax_cols = def
            .taxonomy
            .as_ref()
            .and_then(|t| model::find_table(conn, &t.table).ok())
            .map(|t| t.columns.iter().map(|c| c.name.clone()).filter(|n| !system_col(n)).collect::<Vec<_>>())
            .unwrap_or_default();
        def.output_columns = if tax_cols.is_empty() { vec!["หมวด".into()] } else { tax_cols };
    }
    let instruction = raw
        .get("instruction")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("จัดหมวดจากข้อความตามตารางอ้างอิง")
        .to_string();
    if instruction.chars().count() > 3000 {
        return Err(AppError::new("bad_instruction", "คำสั่งยาวได้ไม่เกิน 3,000 ตัวอักษร"));
    }
    Ok((def, instruction))
}

/// Complete a partial definition (from chat) with `default_def_for` the source table: keys the
/// caller gave with a non-empty value win, the rest come from the defaults. No source given = the
/// largest imported table.
pub fn fill_defaults(conn: &Connection, raw: &Value) -> AppResult<Value> {
    let given = raw.as_object().cloned().unwrap_or_default();
    let source = given
        .get("source_table")
        .or_else(|| given.get("sourceTable"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("t_incidents");
    let source = model::find_table(conn, source)?;
    let mut out = default_def_for(conn, &source.id)?;
    let obj = out.as_object_mut().expect("default def is an object");
    for (k, v) in given {
        let empty = match &v {
            Value::Null => true,
            Value::String(s) => s.trim().is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        };
        if !empty {
            let key = match k.as_str() {
                "sourceTable" => "source_table",
                "textColumns" => "text_columns",
                "outputColumns" => "output_columns",
                "carryColumns" => "carry_columns",
                "extraAiColumns" => "extra_ai_columns",
                "lowConfidence" => "low_confidence",
                other => other,
            };
            obj.insert(key.to_string(), v);
        }
    }
    obj.insert("source_table".into(), json!(source.id));
    // a category table given without output columns → every column of it (+ ความมั่นใจ)
    if raw.get("output_columns").or_else(|| raw.get("outputColumns")).is_none() {
        let tax_id = obj.get("taxonomy").and_then(|t| t.get("table")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Ok(t) = model::find_table(conn, &tax_id) {
            let mut outs: Vec<Value> = t.columns.iter().map(|c| c.name.clone()).filter(|n| !system_col(n)).map(Value::String).collect();
            outs.push(json!(CONFIDENCE_COL));
            obj.insert("output_columns".into(), Value::Array(outs));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisDraft {
    /// None = a new analysis
    pub table_id: Option<String>,
    pub name: String,
    pub instruction: String,
    /// definition with table ids (snake_case keys, as stored)
    pub def: Value,
}

/// The settings window's starting point: the stored definition, or the defaults for a new
/// analysis on `source` (largest imported table when empty).
pub fn analysis_draft(conn: &Connection, table_id: Option<&str>, source: Option<&str>) -> AppResult<AnalysisDraft> {
    if let Some(id) = table_id.map(str::trim).filter(|s| !s.is_empty()) {
        let table = model::find_table(conn, id)?;
        let stored = load_stored(conn, &table.id)?;
        let instruction = if stored.instruction == DEFAULT_INSTRUCTION { String::new() } else { stored.instruction.clone() };
        return Ok(AnalysisDraft { table_id: Some(table.id), name: table.name, instruction, def: serde_json::to_value(&stored.def)? });
    }
    let mut def = fill_defaults(conn, &json!({"source_table": source.unwrap_or("")}))?;
    if let Some(o) = def.as_object_mut() {
        o.remove("instruction");
    }
    let source_name: String = conn
        .query_row("SELECT name FROM tables WHERE id = ?1", [def["source_table"].as_str().unwrap_or("")], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    Ok(AnalysisDraft { table_id: None, name: format!("จัดหมวด {}", clip(&source_name, 60)).trim().to_string(), instruction: String::new(), def })
}

/// Create (no `table_id`) or update an analysis from the settings window. Returns its table id.
pub fn save_analysis(conn: &Connection, table_id: Option<&str>, name: &str, def: &Value, instruction: &str) -> AppResult<String> {
    let instruction = instruction.trim();
    match table_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            let table = model::find_table(conn, id)?;
            let mut body = def.clone();
            body["instruction"] = json!(if instruction.is_empty() { DEFAULT_INSTRUCTION } else { instruction });
            update_analysis(conn, &table.id, &body, None)?;
            let name = name.trim();
            if !name.is_empty() && name != table.name {
                super::tables::rename_doc_table(conn, &table.id, name)?;
            }
            Ok(table.id)
        }
        None => create_analysis(conn, def, Some(instruction).filter(|s| !s.is_empty()), Some(name).filter(|s| !s.trim().is_empty())),
    }
}

/// Add (or replace) one column the AI decides, e.g. ต้นเหตุ = "user หรือ โปรแกรม".
pub fn add_ai_column(conn: &Connection, table_id: &str, name: &str, instruction: &str) -> AppResult<()> {
    let table = model::find_table(conn, table_id)?;
    let stored = load_stored(conn, &table.id)?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || system_col(name) {
        return Err(AppError::new("bad_name", "ชื่อคอลัมน์ต้องไม่ว่างและยาวไม่เกิน 60 ตัวอักษร"));
    }
    let mut def = stored.def.clone();
    def.extra_ai_columns.retain(|e| e.name != name);
    def.extra_ai_columns.push(ExtraAi { name: name.to_string(), instruction: instruction.trim().to_string() });
    update_analysis(conn, &table.id, &serde_json::to_value(&def)?, None)
}

/// (analysis table id, its source table id) for every analysis — the implicit `_src_row` link.
pub fn source_links(conn: &Connection) -> AppResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare("SELECT table_id, def_json FROM analyses")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, def_json) = row?;
        if let Ok(def) = parse_def(&def_json) {
            out.push((id, def.source_table));
        }
    }
    Ok(out)
}

/// Validate a definition without writing anything; returns the resolved source table.
pub fn check_def(conn: &Connection, def_json: &Value) -> AppResult<DocTable> {
    if !def_json.is_object() {
        return Err(AppError::new("bad_def", "คำจำกัดความ Analysis ต้องเป็นวัตถุ JSON"));
    }
    let (def, _) = canonical_def(conn, def_json)?;
    model::find_table(conn, &def.source_table)
}

/// Create an analysis table from `def_json` (object). `instruction` overrides `def.instruction`.
pub fn create_analysis(conn: &Connection, def_json: &Value, instruction: Option<&str>, name: Option<&str>) -> AppResult<String> {
    let mut body = def_json.clone();
    if !body.is_object() {
        return Err(AppError::new("bad_def", "คำจำกัดความ Analysis ต้องเป็นวัตถุ JSON"));
    }
    if let Some(text) = instruction.map(str::trim).filter(|s| !s.is_empty()) {
        body["instruction"] = json!(text);
    }
    let (def, instruction) = canonical_def(conn, &body)?;
    let source = model::find_table(conn, &def.source_table)?;
    let base_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{} · จัดหมวด", source.name));
    let table_name = clean_name(&clip(&base_name, 80))?;
    let taken: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tables WHERE name = ?1 COLLATE NOCASE",
        [&table_name],
        |r| r.get(0),
    )?;
    if taken > 0 {
        return Err(AppError::new("name_taken", "มีตารางชื่อนี้อยู่แล้ว"));
    }
    let id = new_table_id(conn)?;
    let phys_cols = physical_columns(&def);
    let shown = schema_columns(&def);
    if !has_ai_outputs(&def) || shown.is_empty() {
        return Err(AppError::new("bad_def", "ตาราง Analysis ต้องมีอย่างน้อยหนึ่งคอลัมน์ผลลัพธ์"));
    }
    create_physical(conn, &id, &phys_cols)?;
    let sort: i64 = conn.query_row("SELECT COALESCE(MAX(sort), -1) + 1 FROM tables", [], |r| r.get(0))?;
    let (x, y) = (source.box_x + 320.0, source.box_y);
    conn.execute(
        "INSERT INTO tables(id, name, kind, key_column, header_signature, box_x, box_y, collapsed, sort)
         VALUES (?1, ?2, 'analysis', NULL, NULL, ?3, ?4, 0, ?5)",
        params![id, table_name, x, y, sort],
    )?;
    for (i, c) in shown.iter().enumerate() {
        conn.execute(
            "INSERT INTO columns(table_id, name, display_name, type, date_format, sort) VALUES (?1, ?2, ?3, 'text', NULL, ?4)",
            params![id, c, c, i as i64],
        )?;
    }
    conn.execute(
        "INSERT INTO analyses(table_id, def_json, instruction, model, last_run_at, taxonomy_version)
         VALUES (?1, ?2, ?3, NULL, NULL, 1)",
        params![id, serde_json::to_string(&def)?, instruction],
    )?;
    Ok(id)
}

pub fn update_analysis(conn: &Connection, table_id: &str, def_json: &Value, instruction: Option<&str>) -> AppResult<()> {
    let cur = load_stored(conn, table_id)?;
    let mut body = def_json.clone();
    if !body.is_object() {
        body = serde_json::to_value(&cur.def)?;
    }
    if let Some(text) = instruction.map(str::trim).filter(|s| !s.is_empty()) {
        body["instruction"] = json!(text);
    } else if body.get("instruction").is_none() {
        body["instruction"] = json!(cur.instruction);
    }
    let (def, instruction) = canonical_def(conn, &body)?;
    if def.source_table != cur.def.source_table {
        let phys = model::quote_ident(&model::physical_name(table_id)?);
        conn.execute(&format!("DELETE FROM {phys} WHERE COALESCE(_source, '') != 'human'"), [])?;
    }
    let existing = model::column_names(conn, table_id)?;
    let phys = model::quote_ident(&model::physical_name(table_id)?);
    let mut sort = existing.len() as i64;
    for c in physical_columns(&def) {
        if system_col(&c) {
            continue;
        }
        let _ = conn.execute(&format!("ALTER TABLE {phys} ADD COLUMN {} TEXT", model::quote_ident(&c)), []);
    }
    // columns taken out of the definition leave the table's column list (data stays in the table)
    let keep = schema_columns(&def);
    for old in &existing {
        if !keep.iter().any(|k| k == old) {
            conn.execute("DELETE FROM columns WHERE table_id = ?1 AND name = ?2", params![table_id, old])?;
        }
    }
    for c in keep {
        if existing.iter().any(|e| e == &c) {
            continue;
        }
        conn.execute(
            "INSERT INTO columns(table_id, name, display_name, type, date_format, sort) VALUES (?1, ?2, ?2, 'text', NULL, ?3)",
            params![table_id, c, sort],
        )?;
        sort += 1;
    }
    let ver = cur.taxonomy_version.saturating_add(1);
    conn.execute(
        "UPDATE analyses SET def_json = ?1, instruction = ?2, taxonomy_version = ?3 WHERE table_id = ?4",
        params![serde_json::to_string(&def)?, instruction, ver, table_id],
    )?;
    Ok(())
}

pub fn note_taxonomy_changed(conn: &Connection, table_id: &str) -> AppResult<()> {
    let name: String = conn
        .query_row("SELECT name FROM tables WHERE id = ?1", [table_id], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let mut stmt = conn.prepare("SELECT table_id, def_json, taxonomy_version FROM analyses")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?.unwrap_or(1))))?;
    let mut hit = Vec::new();
    for row in rows {
        let (id, def_json, ver) = row?;
        let Ok(def) = parse_def(&def_json) else { continue };
        let Some(tax) = def.taxonomy.as_ref() else { continue };
        if tax.table == table_id || (!name.is_empty() && tax.table == name) {
            hit.push((id, ver.saturating_add(1)));
        }
    }
    for (id, ver) in hit {
        conn.execute("UPDATE analyses SET taxonomy_version = ?1 WHERE table_id = ?2", params![ver, id])?;
    }
    Ok(())
}

pub fn is_referenced(conn: &Connection, table_id: &str) -> AppResult<bool> {
    let name: String = conn
        .query_row("SELECT name FROM tables WHERE id = ?1", [table_id], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let mut stmt = conn.prepare("SELECT table_id, def_json FROM analyses")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, def_json) = row?;
        if id == table_id {
            continue;
        }
        let Ok(def) = parse_def(&def_json) else { continue };
        if def.source_table == table_id || def.source_table == name {
            return Ok(true);
        }
        if let Some(tax) = &def.taxonomy {
            if tax.table == table_id || tax.table == name {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub fn flags(conn: &Connection, table: &DocTable) -> AppResult<AnalysisFlags> {
    if table.kind != "analysis" {
        return Ok(AnalysisFlags { pending_rows: 0, taxonomy_stale: false });
    }
    let stored = match load_stored(conn, &table.id) {
        Ok(s) => s,
        Err(_) => return Ok(AnalysisFlags { pending_rows: 0, taxonomy_stale: false }),
    };
    let pending = pending_new_rows(conn, &stored)?;
    let ran = schema::get_meta(conn, &ran_key(&table.id))?.and_then(|s| s.parse::<i64>().ok());
    let taxonomy_stale = ran.is_some_and(|v| v < stored.taxonomy_version);
    Ok(AnalysisFlags { pending_rows: pending, taxonomy_stale })
}

fn ran_key(id: &str) -> String {
    format!("analysis_ran_tax:{id}")
}

fn pending_new_rows(conn: &Connection, stored: &Stored) -> AppResult<i64> {
    let source = model::physical_name(&stored.def.source_table)?;
    let dest = model::physical_name(&stored.table_id)?;
    let sql = format!(
        "SELECT COUNT(*) FROM {} s WHERE NOT EXISTS (SELECT 1 FROM {} a WHERE a._src_row = s._row)",
        model::quote_ident(&source),
        model::quote_ident(&dest)
    );
    Ok(conn.query_row(&sql, [], |r| r.get(0))?)
}

/// Value of output column `col` for a chosen category row: the taxonomy column of the same name
/// (any column — levels, description, notes …); for older definitions whose output names differ
/// from the taxonomy's, the level at the same position.
fn tax_value(def: &AnalysisDef, levels: &[String], cells: &BTreeMap<String, String>, col: &str) -> String {
    if let Some(v) = cells.get(col) {
        return v.clone();
    }
    category_columns(def).iter().position(|c| c == col).and_then(|i| levels.get(i)).cloned().unwrap_or_default()
}

/// Output columns that identify the category (used to recognise a person's correction): the
/// columns that are taxonomy levels, or by position for older definitions.
fn level_outputs(def: &AnalysisDef) -> Vec<String> {
    let cats = category_columns(def);
    let levels = def.taxonomy.as_ref().map(|t| t.levels.clone()).unwrap_or_default();
    let named: Vec<String> = cats.iter().filter(|c| levels.contains(c)).cloned().collect();
    if !named.is_empty() {
        return named;
    }
    cats.into_iter().take(levels.len().max(1)).collect()
}

/// Output column that shows the answer's confidence (not a category level).
const CONFIDENCE_COL: &str = "ความมั่นใจ";

/// Output columns that hold category values, in taxonomy-level order.
fn category_columns(def: &AnalysisDef) -> Vec<String> {
    def.output_columns.iter().filter(|c| c.as_str() != CONFIDENCE_COL).cloned().collect()
}

fn is_description_name(n: &str) -> bool {
    ["คำอธิบาย", "สรุป", "หมายเหตุ", "description", "desc", "note", "summary"].iter().any(|w| n.contains(w))
}

fn is_examples_name(n: &str) -> bool {
    ["ตัวอย่าง", "example", "keyword", "คำค้น"].iter().any(|w| n.contains(w))
}

/// The category list for a new analysis: a reference table; else a table linked to the source in
/// the model that is smaller than it (an imported "หัวข้อ" list, say); else none.
fn default_taxonomy_table<'a>(conn: &Connection, source: &DocTable, tables: &'a [DocTable]) -> AppResult<Option<&'a DocTable>> {
    if let Some(t) = tables.iter().find(|t| t.kind == "reference" && t.id != source.id) {
        return Ok(Some(t));
    }
    let linked: Vec<String> = model::list_relationships(conn)?
        .into_iter()
        .filter(|r| r.active)
        .filter_map(|r| {
            if r.from_table == source.id {
                Some(r.to_table)
            } else if r.to_table == source.id {
                Some(r.from_table)
            } else {
                None
            }
        })
        .collect();
    Ok(tables
        .iter()
        .filter(|t| t.kind != "analysis" && linked.contains(&t.id) && t.row_count < source.row_count)
        .min_by_key(|t| t.row_count))
}

pub fn default_def_for(conn: &Connection, source_id: &str) -> AppResult<Value> {
    let source = model::find_table(conn, source_id)?;
    let tables = model::list_tables(conn)?;
    let tax = default_taxonomy_table(conn, &source, &tables)?;
    let squash = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    // category columns of the taxonomy table, then its description / examples columns
    let (levels, description, examples) = match tax {
        Some(t) => {
            let mut levels = Vec::new();
            let mut description = None;
            let mut examples = None;
            for c in &t.columns {
                let n = squash(&c.name);
                if is_examples_name(&n) {
                    examples.get_or_insert(c.name.clone());
                } else if is_description_name(&n) {
                    description.get_or_insert(c.name.clone());
                } else if !matches!(c.name.as_str(), "เซอร์วิส" | "ต้นเหตุ" | "รหัส") && !n.contains("service") && n != "code" {
                    levels.push(c.name.clone());
                }
            }
            (levels, description, examples)
        }
        None => (Vec::new(), None, None),
    };
    // The text the AI reads: problem / detail / solution columns — never a column that already is
    // one of the category levels (e.g. ProblemType when the taxonomy has "Problem Type").
    let is_level = |name: &str| levels.iter().any(|l| squash(l) == squash(name));
    let pick_text = |words: &[&str]| -> Vec<String> {
        source
            .columns
            .iter()
            .filter(|c| !is_level(&c.name))
            .filter(|c| {
                let n = squash(&c.name);
                let type_like = n.ends_with("type") || n.ends_with("code") || n.ends_with("ประเภท") || n.ends_with("name");
                !type_like && words.iter().any(|w| n.contains(w))
            })
            .map(|c| c.name.clone())
            .take(3)
            .collect()
    };
    let mut text_columns = pick_text(&["รายละเอียด", "อาการ", "วิธีแก้", "description", "detail", "solution", "remark"]);
    if text_columns.is_empty() {
        text_columns = pick_text(&["ปัญหา", "หัวข้อ", "subject", "summary", "problem"]);
    }
    let text_columns = if text_columns.is_empty() {
        source.columns.iter().filter(|c| c.col_type == "text" && !is_level(&c.name)).take(2).map(|c| c.name.clone()).collect()
    } else {
        text_columns
    };
    let taxonomy = tax.map(|t| {
        json!({
            "table": t.id,
            "group_by_source": source.columns.iter().any(|c| c.name == "เซอร์วิส").then_some("เซอร์วิส"),
            "group_by_taxonomy": t.columns.iter().any(|c| c.name == "เซอร์วิส").then_some("เซอร์วิส"),
            "levels": levels,
            "description": description,
            "examples": examples
        })
    });
    // every column of the category table is filled from the row the AI picks
    let mut output = tax
        .map(|t| t.columns.iter().map(|c| c.name.clone()).filter(|n| !system_col(n)).collect::<Vec<_>>())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| vec!["หมวด".into()]);
    if !output.iter().any(|c| c == "ความมั่นใจ") {
        output.push("ความมั่นใจ".into());
    }
    // Carry identity / context cols onto the analysis box (SPEC §4.2); skip text sent to the LLM.
    let mut carry_columns: Vec<String> = Vec::new();
    if let Some(key) = source.key_column.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !text_columns.iter().any(|c| c == key) {
            carry_columns.push(key.to_string());
        }
    }
    // + the first ticket-number-like, first date-like and first service-like column (not every
    // column whose name happens to contain "date")
    for look in [&["เลข", "ticket", "incident"][..], &["วันที่", "createdate", "opendate", "date", "เดือน", "month"][..], &["เซอร์วิส", "service"][..]] {
        let hit = look.iter().find_map(|w| {
            source.columns.iter().find(|c| {
                let n = c.name.to_lowercase().replace(' ', "");
                n.contains(w) && !text_columns.iter().any(|t| t == &c.name) && !is_level(&c.name)
            })
        });
        if let Some(c) = hit {
            if !carry_columns.iter().any(|t| t == &c.name) {
                carry_columns.push(c.name.clone());
            }
        }
    }
    Ok(json!({
        "source_table": source.id,
        "text_columns": text_columns,
        "taxonomy": taxonomy,
        "output_columns": output,
        "carry_columns": carry_columns,
        "low_confidence": 0.7,
        "instruction": "จัดหมวดจากข้อความตามตารางอ้างอิง"
    }))
}

/// Run one analysis, or when `table_id` is `t_incidents` / empty, run every analysis
/// (creating a default one from the largest imported table when none exists). Offline matcher.
pub fn run_requested(conn: &Connection, table_id: &str, new_rows_only: bool, model: &str) -> AppResult<AnalysisRunProgress> {
    let ids = requested_ids(conn, table_id)?;
    let mut done = 0i64;
    let mut total = 0i64;
    let mut last = String::new();
    for id in &ids {
        let p = run_one(conn, id, new_rows_only, model)?;
        done += p.done;
        total += p.total;
        last = p.run_id;
    }
    Ok(AnalysisRunProgress {
        run_id: last,
        status: "done".into(),
        done,
        total,
        message: Some(format!("จัดหมวดแล้ว {done} แถว")),
    })
}

/// Offline run: cache, then the local word-overlap matcher (`classify_stub`). Used without a
/// Gateway key and by tests. Results are cached under the model name `local` only, so they never
/// stand in for a real model's answers.
pub fn run_one(conn: &Connection, table_id: &str, new_rows_only: bool, model: &str) -> AppResult<AnalysisRunProgress> {
    let _ = model;
    let plan = prepare_run(conn, table_id, new_rows_only, LOCAL_NOTE)?;
    let (mut results, todo) = cached_results(conn, &plan, false)?;
    let taxonomy = load_taxonomy(conn, plan.def.taxonomy.as_ref())?;
    for i in todo {
        let item = &plan.items[i];
        let (fields, confidence, reason) = classify_stub(&plan.def, &item.text, &item.group, &taxonomy);
        results.push((i, RowResult { fields, confidence, reason, source: "ai" }));
    }
    let mut stats = RunStats::default();
    write_results(conn, &plan, &results, &mut stats)?;
    finish_run(conn, &plan, &stats, "done")
}

// ---------------------------------------------------------------- run phases
//
// A run is split so the Gateway is never called while the document lock is held:
// `prepare_run` (lock) → `cached_results` (lock) → LLM batches (no lock) → `write_results` per
// batch (lock) → `finish_run` (lock). `write_results` first removes the row's earlier non-human
// result, so a run that stops half way keeps the old results of the rows it did not reach.

pub struct RunItem {
    pub src_row: i64,
    cells: BTreeMap<String, String>,
    pub text: String,
    pub group: String,
    key: String,
}

#[derive(Debug, Clone)]
pub struct RowResult {
    pub fields: Value,
    pub confidence: f64,
    pub reason: String,
    /// ai | cache | error
    pub source: &'static str,
}

/// results by index into `RunPlan::items`
pub type Indexed = Vec<(usize, RowResult)>;

pub struct RunPlan {
    pub table_id: String,
    pub run_id: String,
    started: String,
    pub model: String,
    instruction: String,
    def: AnalysisDef,
    taxonomy_version: i64,
    pub items: Vec<RunItem>,
}

#[derive(Debug, Clone, Default)]
pub struct RunStats {
    pub done: i64,
    pub cached: i64,
    pub low: i64,
    pub error: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cost: Option<f64>,
}

/// Reasons written by `classify_stub` (older builds cached them under the real model name).
fn is_local_reason(reason: &str) -> bool {
    reason.starts_with("จับคำในตารางหมวดหมู่") || reason.starts_with("ยังไม่พบคำที่ตรง") || reason.starts_with("ไม่มีแถวหมวดหมู่ให้เทียบ")
}

/// Every analysis id a request covers (see `run_requested`), creating the default one if needed.
pub fn requested_ids(conn: &Connection, table_id: &str) -> AppResult<Vec<String>> {
    let table_id = table_id.trim();
    let mut ids: Vec<String> = Vec::new();
    if table_id.is_empty() || table_id == "t_incidents" {
        let mut stmt = conn.prepare("SELECT table_id FROM analyses ORDER BY table_id")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        ids = rows.collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            let tables = model::list_tables(conn)?;
            let source = tables
                .iter()
                .filter(|t| t.kind != "analysis")
                .max_by_key(|t| (t.kind == "imported", t.row_count))
                .ok_or_else(|| AppError::new("no_table", "นำเข้าตารางก่อนจัดหมวด"))?;
            let def = default_def_for(conn, &source.id)?;
            ids.push(create_analysis(conn, &def, None, None)?);
        }
        return Ok(ids);
    }
    let table = model::find_table(conn, table_id)?;
    if table.kind == "analysis" {
        return Ok(vec![table.id]);
    }
    let mut stmt = conn.prepare("SELECT table_id, def_json FROM analyses ORDER BY table_id")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, def_json) = row?;
        if parse_def(&def_json).map(|d| d.source_table == table.id).unwrap_or(false) {
            ids.push(id);
        }
    }
    drop(stmt);
    if ids.is_empty() {
        let def = default_def_for(conn, &table.id)?;
        ids.push(create_analysis(conn, &def, None, None)?);
    }
    Ok(ids)
}

/// Read the rows a run must classify. `new_rows_only` = only source rows with no result yet;
/// otherwise every row except those a person corrected (`_source = 'human'`).
pub fn prepare_run(conn: &Connection, table_id: &str, new_rows_only: bool, model: &str) -> AppResult<RunPlan> {
    let stored = load_stored(conn, table_id)?;
    let source = model::find_table(conn, &stored.def.source_table)?;
    let model = if model.trim().is_empty() { LOCAL_NOTE } else { model.trim() };
    let phys = model::quote_ident(&model::physical_name(table_id)?);
    let src_phys = model::quote_ident(&model::physical_name(&source.id)?);
    let mut skip: HashSet<i64> = HashSet::new();
    {
        let mut stmt = conn.prepare(&format!("SELECT _src_row, _source FROM {phys} WHERE _src_row IS NOT NULL"))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for row in rows {
            let (src, source_flag) = row?;
            let Some(src) = src else { continue };
            let human = source_flag.as_deref() == Some("human");
            if human || new_rows_only {
                skip.insert(src);
            }
        }
    }
    let source_cols: Vec<String> = source.columns.iter().map(|c| c.name.clone()).collect();
    let needed = source_needed(&stored.def, &source_cols);
    for n in &needed {
        if !source.columns.iter().any(|c| c.name == *n) {
            return Err(AppError::new("no_column", format!("ไม่พบคอลัมน์ {n} ในตารางต้นทาง")));
        }
    }
    let select_list = needed.iter().map(|c| model::quote_ident(c)).collect::<Vec<_>>().join(", ");
    let sql = if select_list.is_empty() {
        format!("SELECT _row FROM {src_phys} ORDER BY _row")
    } else {
        format!("SELECT _row, {select_list} FROM {src_phys} ORDER BY _row")
    };
    let mut src_stmt = conn.prepare(&sql)?;
    let mut items = Vec::new();
    let mut q = src_stmt.query([])?;
    while let Some(row) = q.next()? {
        let src_row: i64 = row.get(0)?;
        if skip.contains(&src_row) {
            continue;
        }
        let mut cells = BTreeMap::new();
        for (i, name) in needed.iter().enumerate() {
            cells.insert(name.clone(), row.get::<_, Option<String>>(i + 1)?.unwrap_or_default());
        }
        let text = text_of(&stored.def, &cells);
        let group = stored
            .def
            .taxonomy
            .as_ref()
            .and_then(|t| t.group_by_source.as_deref())
            .map(|c| cells.get(c).cloned().unwrap_or_default())
            .unwrap_or_default();
        let key = cache_key(&stored.instruction, stored.taxonomy_version, model, &text);
        items.push(RunItem { src_row, cells, text, group, key });
    }
    drop(q);
    drop(src_stmt);
    Ok(RunPlan {
        table_id: stored.table_id,
        run_id: uuid::Uuid::new_v4().simple().to_string(),
        started: now_ms().to_string(),
        model: model.to_string(),
        instruction: stored.instruction,
        def: stored.def,
        taxonomy_version: stored.taxonomy_version,
        items,
    })
}

/// Cache hits as results + indexes of the items still to classify. `skip_local` ignores answers of
/// the local matcher (for a run with a real model).
pub fn cached_results(conn: &Connection, plan: &RunPlan, skip_local: bool) -> AppResult<(Indexed, Vec<usize>)> {
    let mut hits = Vec::new();
    let mut todo = Vec::new();
    for (i, item) in plan.items.iter().enumerate() {
        match cache_get(conn, &item.key)? {
            Some((fields, confidence, reason)) if !(skip_local && is_local_reason(&reason)) => {
                hits.push((i, RowResult { fields, confidence, reason, source: "cache" }))
            }
            _ => todo.push(i),
        }
    }
    Ok((hits, todo))
}

/// Write results (index into `plan.items`). Replaces the row's earlier non-human result; never
/// touches a row a person corrected. New AI answers go into the cache; errors do not.
pub fn write_results(conn: &Connection, plan: &RunPlan, results: &[(usize, RowResult)], stats: &mut RunStats) -> AppResult<()> {
    if results.is_empty() {
        return Ok(());
    }
    let phys = model::quote_ident(&model::physical_name(&plan.table_id)?);
    let data_cols: Vec<String> = physical_columns(&plan.def);
    let mut placeholders = String::from("?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8");
    let mut insert_sql = format!(
        "INSERT INTO {phys} (_row, _import_id, _src_row, _confidence, _reason, _source, _ai_fields_json, _updated_at"
    );
    for (i, c) in data_cols.iter().enumerate() {
        insert_sql.push_str(", ");
        insert_sql.push_str(&model::quote_ident(c));
        placeholders.push_str(&format!(", ?{}", i + 9));
    }
    insert_sql.push_str(") VALUES (");
    insert_sql.push_str(&placeholders);
    insert_sql.push(')');
    let tx = conn;
    let mut next_row: i64 = tx.query_row(&format!("SELECT COALESCE(MAX(_row), 0) FROM {phys}"), [], |r| r.get(0))?;
    let stamp = now_ms().to_string();
    {
        let mut human = tx.prepare(&format!("SELECT COUNT(*) FROM {phys} WHERE _src_row = ?1 AND _source = 'human'"))?;
        let mut del = tx.prepare(&format!("DELETE FROM {phys} WHERE _src_row = ?1 AND COALESCE(_source, '') != 'human'"))?;
        let mut insert = tx.prepare(&insert_sql)?;
        for (i, res) in results {
            let Some(item) = plan.items.get(*i) else { continue };
            let n: i64 = human.query_row([item.src_row], |r| r.get(0))?;
            if n > 0 {
                continue;
            }
            del.execute([item.src_row])?;
            match res.source {
                "error" => stats.error += 1,
                "cache" => stats.cached += 1,
                _ => cache_put(tx, &item.key, &res.fields, res.confidence, &res.reason)?,
            }
            if res.source != "error" && res.confidence < plan.def.low_confidence {
                stats.low += 1;
            }
            next_row = next_row.saturating_add(1);
            let mut vals: Vec<SqlValue> = vec![
                SqlValue::Integer(next_row),
                SqlValue::Text(plan.run_id.clone()),
                SqlValue::Integer(item.src_row),
                SqlValue::Real(res.confidence),
                SqlValue::Text(res.reason.clone()),
                SqlValue::Text(res.source.to_string()),
                SqlValue::Text(res.fields.to_string()),
                SqlValue::Text(stamp.clone()),
            ];
            for c in &data_cols {
                let ai_col = plan.def.output_columns.iter().any(|o| o == c) || plan.def.extra_ai_columns.iter().any(|e| &e.name == c);
                let v = if c == CONFIDENCE_COL && res.fields.get(c).is_none() {
                    if res.source == "error" { String::new() } else { format!("{:.2}", res.confidence) }
                } else if ai_col {
                    json_string(&res.fields, c).unwrap_or_else(|| item.cells.get(c).cloned().unwrap_or_default())
                } else {
                    item.cells.get(c).cloned().unwrap_or_default()
                };
                vals.push(SqlValue::Text(v));
            }
            insert.execute(rusqlite::params_from_iter(vals.iter()))?;
            stats.done += 1;
        }
    }
    Ok(())
}

/// Record the run. `status` = done | cancelled | failed; only `done` clears "หมวดหมู่เปลี่ยน".
pub fn finish_run(conn: &Connection, plan: &RunPlan, stats: &RunStats, status: &str) -> AppResult<AnalysisRunProgress> {
    let total = plan.items.len() as i64;
    conn.execute(
        "INSERT INTO runs(id, analysis_id, kind, started_at, finished_at, model, status, rows_total, rows_done, rows_cached, rows_low, rows_error, tokens_in, tokens_out, cost)
         VALUES (?1, ?2, 'analysis', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            plan.run_id,
            plan.table_id,
            plan.started,
            now_ms().to_string(),
            plan.model,
            status,
            total,
            stats.done,
            stats.cached,
            stats.low,
            stats.error,
            stats.tokens_in,
            stats.tokens_out,
            stats.cost.unwrap_or(0.0)
        ],
    )?;
    conn.execute(
        "UPDATE analyses SET model = ?1, last_run_at = ?2 WHERE table_id = ?3",
        params![plan.model, now_ms().to_string(), plan.table_id],
    )?;
    if status == "done" {
        schema::set_meta(conn, &ran_key(&plan.table_id), &plan.taxonomy_version.to_string())?;
    }
    let mut message = format!("จัดหมวดแล้ว {} แถว (แคช {})", stats.done, stats.cached);
    if stats.error > 0 {
        message.push_str(&format!(" · AI ตอบไม่ได้ {} แถว", stats.error));
    }
    if stats.low > 0 {
        message.push_str(&format!(" · ไม่มั่นใจ {} แถว", stats.low));
    }
    Ok(AnalysisRunProgress { run_id: plan.run_id.clone(), status: status.into(), done: stats.done, total, message: Some(message) })
}

// ---------------------------------------------------------------- Gateway classification

/// One taxonomy category as the model sees it, scoped to a group (`""` = every group).
struct LlmCat {
    group: String,
    cat: Cat,
    levels: Vec<String>,
    cells: BTreeMap<String, String>,
}

/// What the LLM batches need, read once under the document lock.
pub struct LlmContext {
    def: AnalysisDef,
    team: String,
    table_label: String,
    cats: Vec<LlmCat>,
    /// group → (ticket text, code) from rows a person corrected
    few_shot: HashMap<String, Vec<(String, String)>>,
}

pub struct BatchJob {
    pub group: String,
    /// indexes into `RunPlan::items`
    pub idx: Vec<usize>,
    texts: Vec<String>,
}

pub struct BatchDone {
    pub results: Vec<(usize, RowResult)>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cost: Option<f64>,
}

const DEFAULT_INSTRUCTION: &str = "จัดหมวดจากข้อความตามตารางอ้างอิง";
const FEW_SHOT_PER_GROUP: usize = 8;

/// Column names shown to the model as the category path: the taxonomy levels.
fn prompt_levels(def: &AnalysisDef) -> Vec<String> {
    def.taxonomy.as_ref().map(|t| t.levels.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| category_columns(def))
}

pub fn llm_context(conn: &Connection, plan: &RunPlan) -> AppResult<LlmContext> {
    let taxonomy = load_taxonomy(conn, plan.def.taxonomy.as_ref())?;
    // the model chooses among the category levels; every output column is then copied from the row
    let levels = prompt_levels(&plan.def);
    let mut cats = Vec::new();
    for (i, hit) in taxonomy.iter().enumerate() {
        if hit.levels.iter().all(|v| v.trim().is_empty()) {
            continue;
        }
        let values: Values = levels.iter().enumerate().map(|(j, l)| (l.clone(), hit.levels.get(j).cloned().unwrap_or_default())).collect();
        cats.push(LlmCat {
            group: hit.group.trim().to_string(),
            cat: Cat { code: format!("C{:03}", i + 1), values, description: hit.description.clone(), examples: hit.examples.clone(), cause: None },
            levels: hit.levels.clone(),
            cells: hit.cells.clone(),
        });
    }
    let few_shot = if cats.is_empty() { HashMap::new() } else { human_examples(conn, plan, &cats)? };
    let table_label: String = conn
        .query_row("SELECT name FROM tables WHERE id = ?1", [&plan.def.source_table], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let team = if plan.instruction.trim() == DEFAULT_INSTRUCTION { String::new() } else { plan.instruction.clone() };
    Ok(LlmContext { def: plan.def.clone(), team, table_label, cats, few_shot })
}

/// Rows a person corrected → (their text, the code of the category they chose), per group.
fn human_examples(conn: &Connection, plan: &RunPlan, cats: &[LlmCat]) -> AppResult<HashMap<String, Vec<(String, String)>>> {
    let phys = model::quote_ident(&model::physical_name(&plan.table_id)?);
    let src_phys = model::quote_ident(&model::physical_name(&plan.def.source_table)?);
    let source_cols: Vec<String> = model::find_table(conn, &plan.def.source_table)
        .map(|t| t.columns.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();
    let needed = source_needed(&plan.def, &source_cols);
    if plan.def.text_columns.is_empty() || plan.def.output_columns.is_empty() {
        return Ok(HashMap::new());
    }
    let src_list = needed.iter().map(|c| format!("s.{}", model::quote_ident(c))).collect::<Vec<_>>().join(", ");
    let out_list = level_outputs(&plan.def).iter().map(|c| format!("a.{}", model::quote_ident(c))).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "SELECT {src_list}, {out_list} FROM {phys} a JOIN {src_phys} s ON s._row = a._src_row WHERE a._source = 'human' ORDER BY a._updated_at DESC LIMIT 400"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut q = stmt.query([])?;
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    while let Some(row) = q.next()? {
        let mut cells = BTreeMap::new();
        for (i, name) in needed.iter().enumerate() {
            cells.insert(name.clone(), row.get::<_, Option<String>>(i)?.unwrap_or_default());
        }
        let cat_cols = level_outputs(&plan.def);
        let chosen: Vec<String> = (0..cat_cols.len())
            .map(|j| row.get::<_, Option<String>>(needed.len() + j).map(|v| v.unwrap_or_default()))
            .collect::<Result<_, _>>()?;
        let group = plan
            .def
            .taxonomy
            .as_ref()
            .and_then(|t| t.group_by_source.as_deref())
            .map(|c| cells.get(c).cloned().unwrap_or_default())
            .unwrap_or_default();
        let code = cats.iter().find(|c| {
            (c.group.is_empty() || group.is_empty() || c.group == group)
                && cat_cols.iter().zip(chosen.iter()).all(|(col, v)| tax_value(&plan.def, &c.levels, &c.cells, col).trim() == v.trim())
        });
        let Some(code) = code else { continue };
        let list = out.entry(group).or_default();
        if list.len() < FEW_SHOT_PER_GROUP {
            list.push((text_of(&plan.def, &cells), code.cat.code.clone()));
        }
    }
    Ok(out)
}

/// Split the items still to classify into batches of one group each.
pub fn make_batches(plan: &RunPlan, todo: &[usize], batch_size: usize) -> Vec<BatchJob> {
    let size = batch_size.clamp(1, 100);
    let mut by_group: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &i in todo {
        if let Some(item) = plan.items.get(i) {
            by_group.entry(item.group.clone()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for (group, idx) in by_group {
        for chunk in idx.chunks(size) {
            out.push(BatchJob {
                group: group.clone(),
                idx: chunk.to_vec(),
                texts: chunk.iter().map(|&i| clip(&plan.items[i].text, 4000)).collect(),
            });
        }
    }
    out
}

fn cats_for<'a>(ctx: &'a LlmContext, group: &str) -> Vec<&'a LlmCat> {
    let scoped: Vec<&LlmCat> = ctx.cats.iter().filter(|c| c.group.is_empty() || group.is_empty() || c.group == group).collect();
    if scoped.is_empty() {
        ctx.cats.iter().collect()
    } else {
        scoped
    }
}

/// Prompt when there is no taxonomy table: the AI fills each output column itself.
fn free_prompt(ctx: &LlmContext, group: &str) -> String {
    let mut cols: Vec<String> = category_columns(&ctx.def).iter().map(|c| format!("- \"{}\"", c.replace('"', "'"))).collect();
    for e in &ctx.def.extra_ai_columns {
        cols.push(format!("- \"{}\": {}", e.name.replace('"', "'"), e.instruction.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    let cat_cols = category_columns(&ctx.def);
    let example: Vec<String> = cat_cols
        .iter()
        .map(|c| c.as_str())
        .chain(ctx.def.extra_ai_columns.iter().map(|e| e.name.as_str()))
        .map(|c| format!("{}:\"...\"", serde_json::to_string(c).unwrap_or_default()))
        .collect();
    let scope = if group.is_empty() { ctx.table_label.clone() } else { format!("{} · {group}", ctx.table_label) };
    let team = if ctx.team.trim().is_empty() { String::new() } else { format!("\nคำสั่งจากทีม:\n{}\n", ctx.team.trim()) };
    format!(
        "คุณคือผู้วิเคราะห์ทิกเก็ตปัญหาของลูกค้า (ตาราง \"{scope}\")\n\
         อ่านข้อความของแต่ละทิกเก็ต แล้วตอบค่าของคอลัมน์ต่อไปนี้ใน \"extra\" เป็นข้อความสั้นภาษาไทย ใช้ชื่อคอลัมน์ตามนี้ทุกตัวอักษร:\n{}\n\
         ใช้ชื่อหมวดเดียวกันกับทิกเก็ตที่มีปัญหาแบบเดียวกัน ไม่สร้างชื่อใหม่ที่ความหมายซ้ำ\n\
         confidence คือความมั่นใจ 0–1 · reason สั้นไม่เกิน 1 ประโยค ภาษาไทย\n{team}\
         ตอบเป็น JSON เท่านั้น ไม่มีข้อความอื่น: {{\"results\":[{{\"id\":\"r1\",\"confidence\":0.9,\"reason\":\"...\",\"extra\":{{{}}}}}]}}\n",
        cols.join("\n"),
        example.join(",")
    )
}

fn answer_to_result(ctx: &LlmContext, cats: &[&LlmCat], a: &crate::classify::parse::Answer) -> RowResult {
    let mut fields = serde_json::Map::new();
    let cat = a.code.as_deref().and_then(|code| cats.iter().find(|c| c.cat.code == code));
    let free = cats.is_empty();
    for col in &ctx.def.output_columns {
        if col == CONFIDENCE_COL {
            continue; // written from the answer's confidence by write_results
        }
        let v = if free {
            a.extra.get(col).cloned().unwrap_or_default()
        } else {
            cat.map(|c| tax_value(&ctx.def, &c.levels, &c.cells, col)).unwrap_or_default()
        };
        fields.insert(col.clone(), json!(v));
    }
    for e in &ctx.def.extra_ai_columns {
        fields.insert(e.name.clone(), json!(a.extra.get(&e.name).cloned().unwrap_or_default()));
    }
    let confidence = if !free && cat.is_none() { a.confidence.min(0.3) } else { a.confidence };
    let reason = if !free && cat.is_none() && a.reason.is_empty() { "ไม่มีหมวดที่ตรง".to_string() } else { a.reason.clone() };
    RowResult { fields: Value::Object(fields), confidence, reason, source: "ai" }
}

fn error_result() -> RowResult {
    RowResult { fields: json!({}), confidence: 0.0, reason: "AI ตอบไม่ครบหลังถามซ้ำ".into(), source: "error" }
}

/// Classify one batch with the Gateway: ask, then ask once more for ids missing or invalid.
pub async fn ask_batch(
    ctx: &LlmContext,
    llm: &crate::classify::LlmFn,
    job: &BatchJob,
    base: std::time::Duration,
) -> AppResult<BatchDone> {
    use crate::classify::{call_with_retry, parse, prompt};
    let cats = cats_for(ctx, &job.group);
    let mut names: Vec<String> = ctx.def.extra_ai_columns.iter().map(|e| e.name.clone()).collect();
    let system = if cats.is_empty() {
        names.splice(0..0, category_columns(&ctx.def));
        free_prompt(ctx, &job.group)
    } else {
        let owned: Vec<Cat> = cats.iter().map(|c| c.cat.clone()).collect();
        let extra: Vec<(String, String)> = ctx.def.extra_ai_columns.iter().map(|e| (e.name.clone(), e.instruction.clone())).collect();
        let label = if job.group.is_empty() { ctx.table_label.clone() } else { job.group.clone() };
        let shots = ctx.few_shot.get(&job.group).cloned().unwrap_or_default();
        prompt::system_prompt(&label, &prompt_levels(&ctx.def), &owned, &shots, &ctx.team, &extra)
    };
    let codes: HashSet<String> = cats.iter().map(|c| c.cat.code.clone()).collect();
    let ids: Vec<String> = (1..=job.idx.len()).map(|i| format!("r{i}")).collect();
    let mut done = BatchDone { results: Vec::new(), tokens_in: 0, tokens_out: 0, cost: None };
    let mut ask = ids.clone();
    let mut answered: HashSet<String> = HashSet::new();
    for _round in 0..2 {
        let msg: Vec<(String, String)> = ask.iter().map(|id| (id.clone(), job.texts[id[1..].parse::<usize>().unwrap_or(1) - 1].clone())).collect();
        let c = call_with_retry(llm, &system, &prompt::user_message(&msg), base, &|| {}).await?;
        done.tokens_in += c.prompt_tokens as i64;
        done.tokens_out += c.completion_tokens as i64;
        if let Some(cost) = c.cost {
            *done.cost.get_or_insert(0.0) += cost;
        }
        let (answers, missing) = parse::parse_reply_with(&c.content, &ask, &codes, &names, false);
        for a in answers {
            let pos = a.id[1..].parse::<usize>().unwrap_or(1) - 1;
            if let Some(&i) = job.idx.get(pos) {
                answered.insert(a.id.clone());
                done.results.push((i, answer_to_result(ctx, &cats, &a)));
            }
        }
        if missing.is_empty() {
            break;
        }
        ask = missing;
    }
    for (pos, id) in ids.iter().enumerate() {
        if !answered.contains(id) {
            done.results.push((job.idx[pos], error_result()));
        }
    }
    Ok(done)
}

/// Source columns named as `@Column` in an AI-column instruction (longest name wins, so
/// `@Create` does not shadow `@CreateDate`). The AI gets their values next to the text.
fn mentioned_columns(def: &AnalysisDef, source_cols: &[String]) -> Vec<String> {
    let mut cols: Vec<&String> = source_cols.iter().collect();
    cols.sort_by_key(|c| std::cmp::Reverse(c.chars().count()));
    let mut out: Vec<String> = Vec::new();
    for e in &def.extra_ai_columns {
        let mut rest = e.instruction.as_str();
        while let Some(at) = rest.find('@') {
            rest = &rest[at + 1..];
            if let Some(c) = cols.iter().find(|c| rest.starts_with(c.as_str())) {
                if !out.contains(c) {
                    out.push((*c).clone());
                }
            }
        }
    }
    out
}

fn source_needed(def: &AnalysisDef, source_cols: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mentioned = mentioned_columns(def, source_cols);
    for n in def
        .text_columns
        .iter()
        .chain(def.carry_columns.iter())
        .chain(def.taxonomy.as_ref().and_then(|t| t.group_by_source.as_ref()))
        .chain(mentioned.iter())
    {
        if !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// What the AI reads for one row: the text columns, then `Column: value` for each @-mentioned
/// column that is not already one of them.
fn text_of(def: &AnalysisDef, cells: &BTreeMap<String, String>) -> String {
    let mut parts: Vec<String> = def.text_columns.iter().filter_map(|c| cells.get(c)).cloned().collect();
    let names: Vec<String> = cells.keys().cloned().collect();
    for c in mentioned_columns(def, &names) {
        if !def.text_columns.contains(&c) {
            if let Some(v) = cells.get(&c) {
                parts.push(format!("{c}: {v}"));
            }
        }
    }
    parts.join("\n")
}

fn load_taxonomy(conn: &Connection, tax: Option<&TaxonomyDef>) -> AppResult<Vec<TaxHit>> {
    let Some(tax) = tax.filter(|t| !t.table.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let table = match model::find_table(conn, &tax.table) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    // levels first (their order is the category path), then every other column of the table
    let mut select: Vec<String> = tax.levels.iter().filter(|c| table.columns.iter().any(|col| col.name == **c)).cloned().collect();
    for c in &table.columns {
        if !select.contains(&c.name) && !system_col(&c.name) {
            select.push(c.name.clone());
        }
    }
    if select.is_empty() {
        return Ok(Vec::new());
    }
    let list = select.iter().map(|c| model::quote_ident(c)).collect::<Vec<_>>().join(", ");
    let sql = format!("SELECT {list} FROM {}", model::quote_ident(&model::physical_name(&table.id)?));
    let mut stmt = conn.prepare(&sql)?;
    let mut q = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = q.next()? {
        let mut levels = Vec::new();
        let mut blob = String::new();
        let mut cells = BTreeMap::new();
        for (i, name) in select.iter().enumerate() {
            let v = row.get::<_, Option<String>>(i)?.unwrap_or_default();
            cells.insert(name.clone(), v.trim().to_string());
            if tax.levels.iter().any(|l| l == name) {
                levels.push(v.clone());
            }
            if tax.description.as_deref() == Some(name.as_str()) || tax.examples.as_deref() == Some(name.as_str()) || tax.levels.iter().any(|l| l == name) {
                blob.push(' ');
                blob.push_str(&v);
            }
        }
        let group = tax
            .group_by_taxonomy
            .as_ref()
            .and_then(|g| select.iter().position(|n| n == g))
            .and_then(|i| row.get::<_, Option<String>>(i).ok().flatten())
            .unwrap_or_default();
        let text_of_col = |col: Option<&String>| -> String {
            col.and_then(|n| select.iter().position(|s| s == n))
                .and_then(|i| row.get::<_, Option<String>>(i).ok().flatten())
                .unwrap_or_default()
        };
        let description = text_of_col(tax.description.as_ref());
        let examples = text_of_col(tax.examples.as_ref());
        out.push(TaxHit { levels, cells, blob, group, description, examples });
    }
    Ok(out)
}

fn classify_stub(def: &AnalysisDef, text: &str, group: &str, taxonomy: &[TaxHit]) -> (Value, f64, String) {
    let low = text.to_lowercase();
    let mut best: Option<(usize, &TaxHit)> = None;
    for hit in taxonomy {
        if !group.is_empty() && !hit.group.is_empty() && hit.group != group {
            continue;
        }
        let mut score = 0usize;
        for level in &hit.levels {
            let t = level.trim();
            if t.chars().count() >= 2 && low.contains(&t.to_lowercase()) {
                score += 3;
            }
        }
        for w in hit.blob.split_whitespace() {
            if w.chars().count() >= 3 && low.contains(&w.to_lowercase()) {
                score += 1;
            }
        }
        if score > 0 && best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, hit));
        }
    }
    let fallback = taxonomy.iter().find(|h| group.is_empty() || h.group == group || h.group.is_empty());
    let (levels, confidence, reason) = if let Some((score, hit)) = best {
        (hit.levels.clone(), if score >= 3 { 0.86 } else { 0.62 }, format!("จับคำในตารางหมวดหมู่ ({score})"))
    } else if let Some(hit) = taxonomy.iter().find(|h| group.is_empty() || h.group == group || h.group.is_empty()) {
        (hit.levels.clone(), 0.35, "ยังไม่พบคำที่ตรง ใช้หมวดแรกของกลุ่ม".to_string())
    } else {
        (Vec::new(), 0.2, "ไม่มีแถวหมวดหมู่ให้เทียบ".to_string())
    };
    let mut fields = serde_json::Map::new();
    let cells = best.map(|(_, h)| h.cells.clone()).or_else(|| fallback.map(|h| h.cells.clone())).unwrap_or_default();
    for name in category_columns(def) {
        let v = tax_value(def, &levels, &cells, &name);
        fields.insert(name, json!(v));
    }
    for extra in &def.extra_ai_columns {
        fields.insert(extra.name.clone(), json!(""));
    }
    (Value::Object(fields), confidence, reason)
}

fn json_string(v: &Value, key: &str) -> Option<String> {
    v.get(key).map(|x| match x {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

fn cache_get(conn: &Connection, key: &str) -> AppResult<Option<(Value, f64, String)>> {
    let row = conn
        .query_row(
            "SELECT fields_json, confidence, reason FROM cache WHERE key = ?1",
            [key],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<String>>(2)?)),
        )
        .optional()?;
    let Some((fields, confidence, reason)) = row else {
        return Ok(None);
    };
    let fields = fields.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    Ok(Some((fields, confidence.unwrap_or(0.0), reason.unwrap_or_default())))
}

fn cache_put(conn: &Connection, key: &str, fields: &Value, confidence: f64, reason: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO cache(key, fields_json, confidence, reason) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET fields_json = excluded.fields_json, confidence = excluded.confidence, reason = excluded.reason",
        params![key, fields.to_string(), confidence, reason],
    )?;
    Ok(())
}

pub fn seed_rows(conn: &Connection, table_id: &str, rows: &[SeedRow]) -> AppResult<usize> {
    let stored = load_stored(conn, table_id)?;
    let data_cols: Vec<String> = physical_columns(&stored.def);
    let phys = model::quote_ident(&model::physical_name(table_id)?);
    let mut placeholders = String::from("?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8");
    let mut sql = format!("INSERT INTO {phys} (_row, _import_id, _src_row, _confidence, _reason, _source, _ai_fields_json, _updated_at");
    for (i, c) in data_cols.iter().enumerate() {
        sql.push_str(", ");
        sql.push_str(&model::quote_ident(c));
        placeholders.push_str(&format!(", ?{}", i + 9));
    }
    sql.push_str(") VALUES (");
    sql.push_str(&placeholders);
    sql.push(')');
    let mut next: i64 = conn.query_row(&format!("SELECT COALESCE(MAX(_row), 0) FROM {phys}"), [], |r| r.get(0))?;
    let stamp = now_ms().to_string();
    let mut stmt = conn.prepare(&sql)?;
    for row in rows {
        next = next.saturating_add(1);
        let fields = Value::Object(row.values.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        let mut vals: Vec<SqlValue> = vec![
            SqlValue::Integer(next),
            SqlValue::Text("legacy".into()),
            SqlValue::Integer(row.src_row),
            match row.confidence {
                Some(c) => SqlValue::Real(c),
                None => SqlValue::Null,
            },
            SqlValue::Text(row.reason.clone()),
            SqlValue::Text(row.source.clone()),
            SqlValue::Text(row.ai_fields_json.clone().unwrap_or_else(|| fields.to_string())),
            SqlValue::Text(stamp.clone()),
        ];
        for c in &data_cols {
            vals.push(SqlValue::Text(row.values.get(c).cloned().unwrap_or_default()));
        }
        stmt.execute(rusqlite::params_from_iter(vals.iter()))?;
    }
    Ok(rows.len())
}

pub fn estimate_rows(conn: &Connection, table_id: &str) -> AppResult<i64> {
    if let Ok(stored) = load_stored(conn, table_id) {
        return pending_new_rows(conn, &stored);
    }
    if let Ok(table) = model::find_table(conn, table_id) {
        return Ok(table.row_count);
    }
    let tables = model::list_tables(conn)?;
    Ok(tables.iter().filter(|t| t.kind != "analysis").map(|t| t.row_count).max().unwrap_or(0))
}

/// Flat ticket-shaped rows for the v0.6 exporters, read from analysis tables.
pub fn rows_as_tickets(conn: &Connection, from: &str, to: &str, service: Option<&str>) -> AppResult<Vec<Row>> {
    let mut stmt = conn.prepare("SELECT table_id FROM analyses ORDER BY table_id")?;
    let ids: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for id in ids {
        let Ok(stored) = load_stored(conn, &id) else { continue };
        let table = model::find_table(conn, &id)?;
        let phys = model::quote_ident(&model::physical_name(&id)?);
        let mut names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
        for c in &stored.def.carry_columns {
            if !names.iter().any(|n| n == c) {
                names.push(c.clone());
            }
        }
        if names.is_empty() {
            continue;
        }
        let list = names.iter().map(|c| model::quote_ident(c)).collect::<Vec<_>>().join(", ");
        let sql = format!("SELECT _row, _confidence, _reason, _source, _ai_fields_json, {list} FROM {phys} ORDER BY _row");
        let mut q = conn.prepare(&sql)?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let mut cells = BTreeMap::new();
            for (i, name) in names.iter().enumerate() {
                cells.insert(name.clone(), r.get::<_, Option<String>>(i + 5)?.unwrap_or_default());
            }
            let date = pick(&cells, &["วันที่", "date"]).unwrap_or_default();
            let month = if date.len() >= 7 && date.as_bytes().get(4) == Some(&b'-') {
                date[..7].to_string()
            } else {
                pick(&cells, &["เดือน", "month"]).unwrap_or_default()
            };
            if !month.is_empty() && !from.is_empty() && !to.is_empty() && (month.as_str() < from || month.as_str() > to) {
                continue;
            }
            let svc = pick(&cells, &["เซอร์วิส", "service"]).unwrap_or_default();
            if let Some(want) = service.filter(|s| !s.is_empty()) {
                if svc != want {
                    continue;
                }
            }
            let src_row = r.get::<_, i64>(0)?;
            let ticket = pick(&cells, &["เลขทิกเก็ต", "เลขอินซิเดนต์", "ticket"]).unwrap_or_else(|| src_row.to_string());
            let problem = if stored.def.text_columns.is_empty() {
                pick(&cells, &["ข้อความปัญหา", "ปัญหา", "รายละเอียด"]).unwrap_or_default()
            } else {
                stored.def.text_columns.iter().filter_map(|c| cells.get(c)).cloned().collect::<Vec<_>>().join("\n")
            };
            let mut fields = Values::new();
            for c in &stored.def.output_columns {
                fields.insert(c.clone(), cells.get(c).cloned().unwrap_or_default());
            }
            let mut source_row = serde_json::Map::new();
            for c in &stored.def.carry_columns {
                source_row.insert(c.clone(), json!(cells.get(c).cloned().unwrap_or_default()));
            }
            let ai: Option<Values> = r.get::<_, Option<String>>(4)?.and_then(|s| serde_json::from_str(&s).ok());
            out.push(Row {
                id: format!("{id}:{}", r.get::<_, i64>(0)?),
                ticket_no: ticket,
                date,
                month,
                service: if svc.is_empty() { table.name.clone() } else { svc },
                problem_text: problem,
                fields,
                ai_fields: ai,
                confidence: r.get(1)?,
                reason: r.get(2)?,
                source: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "pending".into()),
                edited_by: None,
                cause: None,
                ai_cause: None,
                source_row,
                extra: BTreeMap::new(),
                extra_edited: Vec::new(),
            });
        }
    }
    Ok(out)
}

fn pick(cells: &BTreeMap<String, String>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| cells.get(*n).filter(|v| !v.is_empty()).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_mentions_feed_the_ai() {
        let def: AnalysisDef = serde_json::from_value(serde_json::json!({
            "source_table": "t", "text_columns": ["Solution"], "output_columns": ["ปี"],
            "extra_ai_columns": [{"name": "ปี", "instruction": "ปี ค.ศ. จาก @CreateDate ตอบตัวเลข"}]
        }))
        .unwrap();
        let cols = vec!["Create".to_string(), "CreateDate".to_string(), "Solution".to_string()];
        assert_eq!(mentioned_columns(&def, &cols), vec!["CreateDate".to_string()]);
        assert!(source_needed(&def, &cols).contains(&"CreateDate".to_string()));
        let mut cells = BTreeMap::new();
        cells.insert("Solution".to_string(), "รีสตาร์ท".to_string());
        cells.insert("CreateDate".to_string(), "25/11/2026 13:11:25".to_string());
        assert_eq!(text_of(&def, &cells), "รีสตาร์ท
CreateDate: 25/11/2026 13:11:25");
    }
    use crate::document::schema;
    use crate::ingest::Parsed;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema::init(&c, "test").unwrap();
        c
    }

    fn parsed(headers: &[&str], rows: &[&[&str]]) -> Parsed {
        Parsed {
            file_name: "t.csv".into(),
            sheets: vec!["CSV".into()],
            sheet: "CSV".into(),
            headers: headers.iter().map(|s| (*s).to_string()).collect(),
            rows: rows.iter().enumerate().map(|(i, r)| (i + 2, r.iter().map(|c| (*c).to_string()).collect())).collect(),
        }
    }

    #[test]
    fn cache_key_changes_when_instruction_changes() {
        assert_ne!(cache_key("จัดแบบ ก", 1, "m", "เน็ตหลุด"), cache_key("จัดแบบ ข", 1, "m", "เน็ตหลุด"));
        assert_ne!(cache_key("จัด", 1, "m", "เน็ตหลุด"), cache_key("จัด", 2, "m", "เน็ตหลุด"));
    }

    #[test]
    fn new_rows_only_skips_human_and_existing() {
        let c = conn();
        let headers = ["เลข", "เรื่อง"];
        let spec = model::ImportTableSpec {
            path: "a.csv".into(),
            sheet: None,
            name: "ทิกเก็ต".into(),
            kind: "imported".into(),
            key_column: Some("เลข".into()),
            columns: headers.iter().map(|h| model::ImportColumn { name: (*h).to_string(), col_type: "text".into(), date_format: None }).collect(),
        };
        let batch = model::import_parsed(&c, &spec, &parsed(&headers, &[&["A", "เน็ตหลุด"], &["B", "จอไม่ติด"]])).unwrap();
        let def = json!({
            "source_table": batch.table.id,
            "text_columns": ["เรื่อง"],
            "output_columns": ["หมวด"],
            "carry_columns": ["เลข"],
            "instruction": "จัด"
        });
        let id = create_analysis(&c, &def, None, Some("ผล")).unwrap();
        let shown = model::column_names(&c, &id).unwrap();
        assert_eq!(shown, vec!["เลข".to_string(), "หมวด".to_string()], "canvas shows carry + AI outputs");
        let first = run_one(&c, &id, true, "m").unwrap();
        assert_eq!(first.total, 2);
        let phys = model::quote_ident(&model::physical_name(&id).unwrap());
        c.execute(&format!("UPDATE {phys} SET _source = 'human', \"หมวด\" = 'คนแก้' WHERE _src_row = (SELECT _row FROM {} WHERE \"เลข\" = 'A')", model::quote_ident(&model::physical_name(&batch.table.id).unwrap())), []).unwrap();
        let again = run_one(&c, &id, false, "m").unwrap();
        assert_eq!(again.total, 1);
        let human: String = c.query_row(&format!("SELECT \"หมวด\" FROM {phys} WHERE _source = 'human'"), [], |r| r.get(0)).unwrap();
        assert_eq!(human, "คนแก้");
        let more = parsed(&headers, &[&["A", "ซ้ำ"], &["C", "ใหม่"]]);
        model::append_parsed(&c, &batch.table.id, &more).unwrap();
        let third = run_one(&c, &id, true, "m").unwrap();
        assert_eq!(third.total, 1);
        let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {phys}"), [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3);
        let kept: String = c.query_row(&format!("SELECT \"หมวด\" FROM {phys} WHERE _source = 'human'"), [], |r| r.get(0)).unwrap();
        assert_eq!(kept, "คนแก้");
    }

    // ------------------------------------------------------------ Gateway path (fake LLM)

    use crate::classify::LlmFn;
    use crate::llm::Completion;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    fn import(c: &Connection, name: &str, kind: &str, key: Option<&str>, headers: &[&str], rows: &[&[&str]]) -> String {
        let spec = model::ImportTableSpec {
            path: format!("{name}.csv"),
            sheet: None,
            name: name.into(),
            kind: kind.into(),
            key_column: key.map(|k| k.to_string()),
            columns: headers.iter().map(|h| model::ImportColumn { name: (*h).to_string(), col_type: "text".into(), date_format: None }).collect(),
        };
        model::import_parsed(c, &spec, &parsed(headers, rows)).unwrap().table.id
    }

    /// Answers every ticket: text containing "หลุด" → the category whose หัวข้อย่อย is "หลุด",
    /// otherwise the first code listed. Leaves out the id `skip` in the first round only.
    fn fake(calls: Arc<AtomicU32>, skip: Option<&'static str>) -> LlmFn {
        Arc::new(move |system: String, user: String| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let codes: Vec<(String, String)> = system
                    .lines()
                    .filter(|l| l.starts_with('C') && l.contains(" | "))
                    .map(|l| {
                        let parts: Vec<&str> = l.split(" | ").collect();
                        (parts[0].to_string(), parts.get(2).copied().unwrap_or("").to_string())
                    })
                    .collect();
                let msg: Value = serde_json::from_str(&user).unwrap();
                let mut results = Vec::new();
                for t in msg["tickets"].as_array().unwrap() {
                    let id = t["id"].as_str().unwrap();
                    if n == 0 && Some(id) == skip {
                        continue;
                    }
                    let text = t["text"].as_str().unwrap();
                    let code = if text.contains("หลุด") {
                        codes.iter().find(|(_, sub)| sub == "หลุด").map(|c| c.0.clone())
                    } else {
                        codes.first().map(|c| c.0.clone())
                    };
                    results.push(json!({"id": id, "code": code, "confidence": 0.9, "reason": "ทดสอบ", "extra": {"verify": "User"}}));
                }
                Ok(Completion { content: json!({ "results": results }).to_string(), prompt_tokens: 50, completion_tokens: 5, cost: Some(0.01), tool_calls: vec![], raw_tool_calls: None })
            })
        })
    }

    fn run_llm(c: &Connection, id: &str, new_only: bool, llm: &LlmFn) -> (AnalysisRunProgress, RunStats) {
        let plan = prepare_run(c, id, new_only, "gpt-x").unwrap();
        let (hits, todo) = cached_results(c, &plan, true).unwrap();
        let ctx = llm_context(c, &plan).unwrap();
        let mut stats = RunStats::default();
        write_results(c, &plan, &hits, &mut stats).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for job in make_batches(&plan, &todo, 2) {
            let done = rt.block_on(ask_batch(&ctx, llm, &job, std::time::Duration::from_millis(1))).unwrap();
            stats.tokens_in += done.tokens_in;
            write_results(c, &plan, &done.results, &mut stats).unwrap();
        }
        (finish_run(c, &plan, &stats, "done").unwrap(), stats)
    }

    #[test]
    fn gateway_run_maps_codes_to_taxonomy_levels_and_respects_human_rows() {
        let c = conn();
        let src = import(&c, "ทิกเก็ต", "imported", Some("เลข"), &["เลข", "เรื่อง", "เซอร์วิส"], &[
            &["A", "เน็ตหลุดทุกคืน", "Internet"],
            &["B", "ทีวีภาพค้าง", "TV"],
            &["C", "เน็ตหลุดบ่อย", "Internet"],
        ]);
        let tax = import(&c, "หมวดหมู่", "reference", None, &["เซอร์วิส", "หัวข้อหลัก", "หัวข้อย่อย", "คำอธิบาย"], &[
            &["Internet", "การเชื่อมต่อ", "ช้า", "ความเร็วต่ำ"],
            &["Internet", "การเชื่อมต่อ", "หลุด", "หลุดเป็นช่วง"],
            &["TV", "ภาพ", "ค้าง", "ภาพนิ่ง"],
        ]);
        let def = json!({
            "source_table": src, "text_columns": ["เรื่อง"], "carry_columns": ["เลข"],
            "taxonomy": {"table": tax, "group_by_source": "เซอร์วิส", "group_by_taxonomy": "เซอร์วิส",
                         "levels": ["หัวข้อหลัก", "หัวข้อย่อย"], "description": "คำอธิบาย"},
            "extra_ai_columns": [{"name": "verify", "instruction": "User หรือ Program"}],
            "instruction": "จัดตามอาการ"
        });
        let id = create_analysis(&c, &def, None, Some("ผล")).unwrap();
        let phys = model::quote_ident(&model::physical_name(&id).unwrap());
        let calls = Arc::new(AtomicU32::new(0));
        // r1 of the first batch is left out once → asked again in a second round
        let llm = fake(calls.clone(), Some("r1"));
        let (p, stats) = run_llm(&c, &id, true, &llm);
        assert_eq!((p.done, p.total, stats.error), (3, 3, 0));
        assert!(stats.tokens_in > 0);
        let sub = |no: &str| -> (String, String, String) {
            c.query_row(&format!("SELECT \"หัวข้อย่อย\", verify, _source FROM {phys} WHERE \"เลข\" = ?1"), [no], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
        };
        assert_eq!(sub("A"), ("หลุด".into(), "User".into(), "ai".into()));
        assert_eq!(sub("B").0, "ค้าง", "TV tickets only see TV categories");
        assert_eq!(sub("C").0, "หลุด");
        let first_calls = calls.load(Ordering::SeqCst);
        assert!(first_calls >= 3, "two groups + one re-ask, got {first_calls}");

        // a person corrects A; a full re-run hits the cache for B/C and never touches A
        c.execute(&format!("UPDATE {phys} SET _source = 'human', \"หัวข้อย่อย\" = 'ช้า', \"หัวข้อหลัก\" = 'การเชื่อมต่อ' WHERE \"เลข\" = 'A'"), []).unwrap();
        let (again, stats) = run_llm(&c, &id, false, &llm);
        assert_eq!((again.total, stats.cached), (2, 2));
        assert_eq!(calls.load(Ordering::SeqCst), first_calls, "all answers came from the cache");
        assert_eq!(sub("A"), ("ช้า".into(), "User".into(), "human".into()));
        let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {phys}"), [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3, "re-run replaces rows instead of adding");

        // the corrected row becomes a few-shot example for its group
        let plan = prepare_run(&c, &id, false, "gpt-x").unwrap();
        let ctx = llm_context(&c, &plan).unwrap();
        let shots = ctx.few_shot.get("Internet").cloned().unwrap_or_default();
        assert_eq!(shots.len(), 1);
        assert!(shots[0].0.contains("เน็ตหลุดทุกคืน"));
    }

    #[test]
    fn gateway_run_without_taxonomy_fills_outputs_from_extra_and_marks_errors() {
        let c = conn();
        let src = import(&c, "ทิกเก็ต", "imported", Some("เลข"), &["เลข", "เรื่อง"], &[&["A", "จอดำ"], &["B", "เสียงไม่มา"]]);
        let def = json!({"source_table": src, "text_columns": ["เรื่อง"], "output_columns": ["หมวด"], "carry_columns": ["เลข"]});
        let id = create_analysis(&c, &def, None, Some("ผล")).unwrap();
        let llm: LlmFn = Arc::new(|system: String, _user: String| {
            Box::pin(async move {
                assert!(system.contains("\"หมวด\""), "free prompt names the output column");
                // answers r1 only, never r2 → r2 is an error after the re-ask
                let content = json!({"results": [{"id": "r1", "confidence": 0.8, "reason": "x", "extra": {"หมวด": "จอภาพ"}}]}).to_string();
                Ok(Completion { content, prompt_tokens: 1, completion_tokens: 1, cost: None, tool_calls: vec![], raw_tool_calls: None })
            })
        });
        let (p, stats) = run_llm(&c, &id, true, &llm);
        assert_eq!((p.done, stats.error), (2, 1));
        let phys = model::quote_ident(&model::physical_name(&id).unwrap());
        let a: (String, String) = c.query_row(&format!("SELECT \"หมวด\", _source FROM {phys} WHERE \"เลข\" = 'A'"), [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(a, ("จอภาพ".into(), "ai".into()));
        let b: String = c.query_row(&format!("SELECT _source FROM {phys} WHERE \"เลข\" = 'B'"), [], |r| r.get(0)).unwrap();
        assert_eq!(b, "error");
        // errors are not cached: a full re-run asks the model about B again
        let plan = prepare_run(&c, &id, false, "gpt-x").unwrap();
        let (hits, todo) = cached_results(&c, &plan, true).unwrap();
        assert_eq!((hits.len(), todo.len()), (1, 1));
    }

    #[test]
    fn chat_def_with_ticket_word_gets_linked_topic_table_and_sensible_columns() {
        let c = conn();
        let src = import(&c, "S1550 Helpdesk Incident", "imported", Some("CaseNo"), &["CaseNo", "Category", "SubCategory", "ProductType", "ProblemType", "InteractDescription", "Solution", "CreateDate"], &[
            &["1", "POS", "Printer", "HW", "พิมพ์ไม่ออก", "เครื่องพิมพ์ใบเสร็จไม่ออก", "เปลี่ยนกระดาษ", "2026-10-01"],
            &["2", "POS", "Login", "SW", "เข้าไม่ได้", "ล็อกอินไม่ได้", "รีเซ็ตรหัส", "2026-10-02"],
            &["3", "POS", "Printer", "HW", "พิมพ์ไม่ออก", "พิมพ์ซ้ำ", "รีสตาร์ท", "2026-10-03"],
        ]);
        let topics = import(&c, "หัวข้อ", "imported", None, &["Category", "SubCategory", "ProductType", "Problem Type", "สรุปวิเคราะห์ Call"], &[
            &["POS", "Printer", "HW", "พิมพ์ไม่ออก", "ปัญหาเครื่องพิมพ์"],
            &["POS", "Login", "SW", "เข้าไม่ได้", "ปัญหาบัญชี"],
        ]);
        model::create_relationship(&c, &src, "SubCategory", &topics, "SubCategory").unwrap();
        // the chat model names "the ticket table" instead of the real name
        let def = fill_defaults(&c, &json!({"source_table": "ทิกเก็ต", "instruction": "จัดตามอาการ"})).unwrap();
        assert_eq!(def["source_table"], json!(src));
        assert_eq!(def["taxonomy"]["table"], json!(topics), "linked imported list is the taxonomy");
        assert_eq!(def["taxonomy"]["levels"], json!(["Category", "SubCategory", "ProductType", "Problem Type"]));
        assert_eq!(def["taxonomy"]["description"], json!("สรุปวิเคราะห์ Call"));
        assert_eq!(def["text_columns"], json!(["InteractDescription", "Solution"]), "no category columns in the AI's text");
        assert_eq!(def["instruction"], json!("จัดตามอาการ"));
        let table = check_def(&c, &def).unwrap();
        assert_eq!(table.id, src);
        let id = create_analysis(&c, &def, None, None).unwrap();
        let p = run_one(&c, &id, true, "").unwrap();
        assert_eq!(p.total, 3);
        // an unknown name still fails, and says which tables exist
        let err = fill_defaults(&c, &json!({"source_table": "ไม่มีจริง"})).unwrap_err();
        assert!(err.message.contains("หัวข้อ"), "{}", err.message);
    }

    #[test]
    fn settings_window_draft_save_and_ai_decided_column() {
        let c = conn();
        let src = import(&c, "ทิกเก็ต", "imported", Some("เลข"), &["เลข", "รายละเอียด", "Solution"], &[&["A", "ล็อกอินไม่ได้", "รีเซ็ตรหัส"], &["B", "จอขาว", "เคลียร์แคช"]]);
        let topics = import(&c, "หัวข้อ", "reference", None, &["หมวด", "ย่อย", "สรุป"], &[&["Login", "รหัสผิด", "ให้รีเซ็ต"], &["Display", "จอขาว", "เคลียร์แคช"]]);
        let draft = analysis_draft(&c, None, Some(&src)).unwrap();
        assert!(draft.table_id.is_none());
        assert_eq!(draft.def["output_columns"], json!(["หมวด", "ย่อย", "สรุป", "ความมั่นใจ"]), "every reference column + confidence");
        // the user ticks two text columns and adds an AI-decided column
        let mut def = draft.def.clone();
        def["text_columns"] = json!(["รายละเอียด", "Solution"]);
        def["extra_ai_columns"] = json!([{"name": "ต้นเหตุ", "instruction": "ตอบ user หรือ โปรแกรม"}]);
        let id = save_analysis(&c, None, "ผล AI", &def, "").unwrap();
        let shown = model::column_names(&c, &id).unwrap();
        assert!(shown.contains(&"ต้นเหตุ".to_string()) && shown.contains(&"สรุป".to_string()), "{shown:?}");
        let llm: LlmFn = Arc::new(|system: String, user: String| {
            Box::pin(async move {
                assert!(system.contains("\"ต้นเหตุ\": ตอบ user หรือ โปรแกรม"));
                assert!(user.contains("รีเซ็ตรหัส"), "both text columns are sent");
                let msg: Value = serde_json::from_str(&user).unwrap();
                let results: Vec<Value> = msg["tickets"].as_array().unwrap().iter().map(|t| json!({"id": t["id"], "code": "C001", "confidence": 0.9, "reason": "r", "extra": {"ต้นเหตุ": "user"}})).collect();
                Ok(Completion { content: json!({"results": results}).to_string(), prompt_tokens: 1, completion_tokens: 1, cost: None, tool_calls: vec![], raw_tool_calls: None })
            })
        });
        let (p, _) = run_llm(&c, &id, true, &llm);
        assert_eq!(p.done, 2);
        let phys = model::quote_ident(&model::physical_name(&id).unwrap());
        let row: (String, String, String) = c.query_row(&format!("SELECT \"หมวด\", \"สรุป\", \"ต้นเหตุ\" FROM {phys} LIMIT 1"), [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(row, ("Login".into(), "ให้รีเซ็ต".into(), "user".into()));
        // edit: drop สรุป from the outputs → it leaves the table's column list; add another via chat tool
        let mut def2 = analysis_draft(&c, Some(&id), None).unwrap().def;
        def2["output_columns"] = json!(["หมวด", "ย่อย", "ความมั่นใจ"]);
        save_analysis(&c, Some(&id), "ผล AI", &def2, "").unwrap();
        add_ai_column(&c, &id, "ความเร่งด่วน", "สูง กลาง ต่ำ").unwrap();
        let shown = model::column_names(&c, &id).unwrap();
        assert!(!shown.contains(&"สรุป".to_string()) && shown.contains(&"ความเร่งด่วน".to_string()), "{shown:?}");
        let _ = topics;
    }

    #[test]
    fn data_view_joins_analysis_source_and_topics_without_duplicating_rows() {
        use crate::document::tables::{query_doc_table, DocTableQuery};
        let c = conn();
        let src = import(&c, "ทิกเก็ต", "imported", Some("เลข"), &["เลข", "เรื่อง", "Sub"], &[&["A", "พิมพ์ไม่ออก", "Printer"], &["B", "เข้าไม่ได้", "Login"], &["C", "อื่น", "ไม่มีในหัวข้อ"]]);
        // two topic rows share Sub = Printer: a plain join would duplicate ticket A
        let topics = import(&c, "หัวข้อ", "reference", None, &["Sub", "สรุป"], &[&["Printer", "เครื่องพิมพ์ 1"], &["Printer", "เครื่องพิมพ์ 2"], &["Login", "บัญชี"]]);
        let lonely = import(&c, "อื่นๆ", "imported", None, &["x", "y"], &[&["1", "2"]]);
        model::create_relationship(&c, &src, "Sub", &topics, "Sub").unwrap();
        let id = create_analysis(&c, &json!({"source_table": src, "text_columns": ["เรื่อง"], "output_columns": ["หมวด"]}), None, Some("ผล")).unwrap();
        run_one(&c, &id, true, "").unwrap();
        let q = |table: &str, cols: &[&str]| {
            query_doc_table(&c, &DocTableQuery { table_id: table.into(), offset: 0, limit: 50, search: None, columns: Some(cols.iter().map(|s| s.to_string()).collect()) }).unwrap()
        };
        // analysis → source (implicit _src_row link) → topics (drawn line): 2 hops
        let page = q(&id, &["หมวด", "ทิกเก็ต.เลข", "ทิกเก็ต.เรื่อง", "หัวข้อ.สรุป", "อื่นๆ.x"]);
        assert_eq!(page.total, 3, "one row per analysis row");
        assert_eq!(page.unlinked, vec!["อื่นๆ.x".to_string()]);
        let row = |no: &str| page.rows.iter().find(|r| r["ทิกเก็ต.เลข"] == no).unwrap().clone();
        assert_eq!(row("A")["หัวข้อ.สรุป"], "เครื่องพิมพ์ 1", "first matching topic row");
        assert_eq!(row("B")["ทิกเก็ต.เรื่อง"], "เข้าไม่ได้");
        assert_eq!(row("C")["หัวข้อ.สรุป"], "");
        // from the source side too, and search covers joined columns
        let page = query_doc_table(&c, &DocTableQuery { table_id: src.clone(), offset: 0, limit: 50, search: Some("บัญชี".into()), columns: Some(vec!["เลข".into(), "หัวข้อ.สรุป".into(), "ผล.หมวด".into()]) }).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.rows[0]["เลข"], "B");
        let _ = lonely;
        // pivot on the analysis table by a topic column two hops away: counts stay one per ticket
        let pq: crate::document::report::PivotQueryV2 = serde_json::from_value(json!({
            "tableId": id,
            "rows": [{"column": "สรุป", "tableId": topics}],
            "values": [{"column": "", "agg": "count"}]
        }))
        .unwrap();
        let res = crate::document::report::pivot_query_v2(&c, &pq).unwrap();
        assert_eq!(res.grand, vec![3.0], "no ticket counted twice");
        let printer = res.rows.iter().find(|r| r.key == "เครื่องพิมพ์ 1").unwrap();
        assert_eq!(printer.totals, vec![1.0]);
    }

    /// Real files: `INCASK_REAL_TICKETS` / `INCASK_REAL_TOPICS` (CSV). `cargo test real_files -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_files_end_to_end_with_fake_llm() {
        let (Ok(tp), Ok(xp)) = (std::env::var("INCASK_REAL_TICKETS"), std::env::var("INCASK_REAL_TOPICS")) else { return };
        let c = conn();
        let load = |p: &str, name: &str, kind: &str, key: Option<&str>| -> String {
            let parsed = crate::ingest::load(std::path::Path::new(p), None).unwrap();
            let spec = model::ImportTableSpec {
                path: p.into(),
                sheet: None,
                name: name.into(),
                kind: kind.into(),
                key_column: key.map(str::to_string),
                columns: parsed.headers.iter().map(|h| model::ImportColumn { name: h.clone(), col_type: "text".into(), date_format: None }).collect(),
            };
            let b = model::import_parsed(&c, &spec, &parsed).unwrap();
            println!("{name}: {} rows ({} parsed)", b.table.row_count, parsed.rows.len());
            b.table.id
        };
        let src = load(&tp, "S1550 Helpdesk", "imported", Some("TicketNumber"));
        let tax = load(&xp, "หัวข้อ", "reference", None);
        model::create_relationship(&c, &src, "SubCategory", &tax, "SubCategory").unwrap();
        let def = fill_defaults(&c, &json!({"source_table": "ทิกเก็ต"})).unwrap();
        println!("def = {}", serde_json::to_string_pretty(&def).unwrap());
        let id = create_analysis(&c, &def, None, Some("จัดหมวดทิกเก็ต")).unwrap();
        let plan = prepare_run(&c, &id, true, "gpt-x").unwrap();
        let ctx = llm_context(&c, &plan).unwrap();
        println!("items {} · cats {} · groups {:?}", plan.items.len(), ctx.cats.len(), ctx.cats.iter().map(|x| x.group.clone()).collect::<HashSet<_>>());
        let calls = Arc::new(AtomicU32::new(0));
        let (p, stats) = run_llm(&c, &id, true, &fake(calls.clone(), None));
        println!("done {} / {} · error {} · calls {} · {:?}", p.done, p.total, stats.error, calls.load(Ordering::SeqCst), p.message);
        let first = cats_for(&ctx, "");
        let sys = crate::classify::prompt::system_prompt("x", &prompt_levels(&ctx.def), &first.iter().map(|c| c.cat.clone()).collect::<Vec<_>>(), &[], "", &[]);
        println!("prompt chars {}\n{}", sys.chars().count(), sys.chars().take(1500).collect::<String>());
        assert!(!sys.contains("| ความมั่นใจ |"), "confidence is not a category level");
        assert!(p.done > 0);
        let phys = model::quote_ident(&model::physical_name(&id).unwrap());
        let empty: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {phys} WHERE COALESCE(\"ความมั่นใจ\", '') = ''"), [], |r| r.get(0)).unwrap();
        assert_eq!(empty, 0, "confidence column filled");
        // every reference column is an output, filled from the chosen category row
        assert!(def["output_columns"].as_array().unwrap().iter().any(|c| c == "สรุปวิเคราะห์ Call"), "{}", def["output_columns"]);
        let filled: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {phys} WHERE COALESCE(\"สรุปวิเคราะห์ Call\", '') != ''"), [], |r| r.get(0)).unwrap();
        println!("สรุปวิเคราะห์ Call filled on {filled} rows");
        assert!(filled > 0);
    }

    #[test]
    fn local_matcher_answers_never_stand_in_for_a_real_model() {
        let c = conn();
        let src = import(&c, "ทิกเก็ต", "imported", Some("เลข"), &["เลข", "เรื่อง"], &[&["A", "จอดำ"]]);
        let def = json!({"source_table": src, "text_columns": ["เรื่อง"], "output_columns": ["หมวด"]});
        let id = create_analysis(&c, &def, None, Some("ผล")).unwrap();
        run_one(&c, &id, true, "gpt-x").unwrap();
        let plan = prepare_run(&c, &id, false, "gpt-x").unwrap();
        let (hits, todo) = cached_results(&c, &plan, true).unwrap();
        assert_eq!((hits.len(), todo.len()), (0, 1), "offline run is cached under `local`, not the model");
        // an older build cached the matcher under the real model name: still ignored
        let fields = json!({"หมวด": ""});
        cache_put(&c, &plan.items[0].key, &fields, 0.2, "ไม่มีแถวหมวดหมู่ให้เทียบ").unwrap();
        let (hits, _) = cached_results(&c, &plan, true).unwrap();
        assert!(hits.is_empty());
    }
}
