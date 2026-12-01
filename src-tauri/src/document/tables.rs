//! Frontend-facing table CRUD on the open working copy (SPEC_v2 §4.1, §5).
//! Shapes match `DocTableSummary` / `DocRelationship` in `src/lib/types.ts`.
//! Stored kinds stay `imported` | `reference` | `analysis`. The canvas kind is `import` | `analysis`.

use super::analysis;
use super::model::{self, DocTable, ImportColumn, ImportTableSpec};
use crate::errors::{AppError, AppResult};
use crate::ingest::{self, Parsed};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

const BOX_W: f64 = 240.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocColumn {
    pub name: String,
    pub kind: String,
    pub key: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTableSummary {
    pub id: String,
    pub name: String,
    pub row_count: i64,
    pub kind: String,
    #[serde(rename = "box")]
    pub r#box: DocBox,
    pub columns: Vec<DocColumn>,
    pub pending_rows: i64,
    pub taxonomy_stale: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTableDescribe {
    #[serde(flatten)]
    pub table: DocTableSummary,
    pub sample_rows: Vec<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocRelationship {
    pub id: String,
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
    pub cardinality: String,
    pub active: bool,
    pub match_pct: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipInput {
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
    #[serde(default)]
    pub cardinality: Option<String>,
    #[serde(default)]
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipPatch {
    #[serde(default)]
    pub cardinality: Option<String>,
    #[serde(default)]
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTableImportResult {
    pub table_id: String,
    pub name: String,
    pub row_count: i64,
    pub duplicate_skipped: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTableQuery {
    pub table_id: String,
    #[serde(default)]
    pub offset: i64,
    #[serde(default)]
    pub limit: i64,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub columns: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTablePage {
    pub total: i64,
    pub columns: Vec<DocColumn>,
    pub rows: Vec<serde_json::Map<String, serde_json::Value>>,
}

fn ui_kind(kind: &str) -> String {
    if kind == "analysis" { "analysis".into() } else { "import".into() }
}

fn ui_col_kind(ty: &str) -> String {
    match ty {
        "number" => "number".into(),
        "date" | "datetime" => "date".into(),
        "bool" => "bool".into(),
        _ => "text".into(),
    }
}

fn card_out(card: &str) -> String {
    match card {
        model::ONE_TO_MANY => "one_many".into(),
        model::MANY_TO_ONE => "many_one".into(),
        model::ONE_TO_ONE => "one_one".into(),
        "many_to_many" => "many_many".into(),
        other => other.to_string(),
    }
}

fn card_in(card: &str) -> AppResult<&'static str> {
    match card.trim() {
        "one_many" | "one_to_many" => Ok(model::ONE_TO_MANY),
        "many_one" | "many_to_one" => Ok(model::MANY_TO_ONE),
        "one_one" | "one_to_one" => Ok(model::ONE_TO_ONE),
        _ => Err(AppError::new("bad_cardinality", "ความสัมพันธ์ต้องเป็น 1:1, 1:หลาย หรือ หลาย:1")),
    }
}

fn to_summary(conn: &Connection, table: &DocTable) -> AppResult<DocTableSummary> {
    let flags = analysis::flags(conn, table)?;
    let key = table.key_column.as_deref();
    Ok(DocTableSummary {
        id: table.id.clone(),
        name: table.name.clone(),
        row_count: table.row_count,
        kind: ui_kind(&table.kind),
        r#box: DocBox {
            x: table.box_x,
            y: table.box_y,
            w: BOX_W,
            h: if table.collapsed { 48.0 } else { (72.0 + table.columns.len() as f64 * 22.0).clamp(120.0, 360.0) },
            collapsed: table.collapsed,
        },
        columns: table
            .columns
            .iter()
            .map(|c| DocColumn { name: c.name.clone(), kind: ui_col_kind(&c.col_type), key: key == Some(c.name.as_str()) })
            .collect(),
        pending_rows: flags.pending_rows,
        taxonomy_stale: flags.taxonomy_stale,
    })
}

fn to_rel(rel: &model::RelationshipDto) -> DocRelationship {
    DocRelationship {
        id: rel.id.clone(),
        from_table: rel.from_table.clone(),
        from_col: rel.from_col.clone(),
        to_table: rel.to_table.clone(),
        to_col: rel.to_col.clone(),
        cardinality: card_out(&rel.cardinality),
        active: rel.active,
        match_pct: rel.match_rate.unwrap_or(0.0) * 100.0,
    }
}

pub fn list_doc_tables(conn: &Connection) -> AppResult<Vec<DocTableSummary>> {
    let tables = model::list_tables(conn)?;
    let mut out = Vec::with_capacity(tables.len());
    for t in &tables {
        out.push(to_summary(conn, t)?);
    }
    Ok(out)
}

pub fn describe_doc_table(conn: &Connection, table_id: &str) -> AppResult<DocTableDescribe> {
    let described = model::describe_table(conn, table_id)?;
    let table = to_summary(conn, &described.table)?;
    let mut sample_rows = Vec::new();
    for row in described.sample_rows {
        let mut map = serde_json::Map::new();
        for (col, cell) in table.columns.iter().zip(row.iter()) {
            map.insert(col.name.clone(), serde_json::Value::String(cell.clone()));
        }
        sample_rows.push(map);
    }
    Ok(DocTableDescribe { table, sample_rows })
}

fn guess_key(headers: &[String]) -> Option<String> {
    const WORDS: [&str; 6] = ["เลขอินซิเดนต์", "เลขทิกเก็ต", "ticket", "incident", "เลขที่", "case"];
    headers.iter().find(|h| {
        let l = h.to_lowercase();
        WORDS.iter().any(|w| l.contains(w))
    }).cloned()
}

pub fn import_doc_table(conn: &Connection, path: &Path, sheet: Option<&str>) -> AppResult<DocTableImportResult> {
    let parsed = ingest::load(path, sheet)?;
    import_parsed(conn, &parsed)
}

pub fn import_parsed(conn: &Connection, parsed: &Parsed) -> AppResult<DocTableImportResult> {
    let preview = model::preview_parsed(conn, parsed)?;
    let batch = if let Some(id) = preview.matched_table_id.as_deref() {
        model::append_parsed(conn, id, parsed)?
    } else {
        let spec = ImportTableSpec {
            path: parsed.file_name.clone(),
            sheet: Some(parsed.sheet.clone()),
            name: preview.suggested_name.clone(),
            kind: "imported".into(),
            key_column: guess_key(&parsed.headers),
            columns: preview
                .columns
                .iter()
                .map(|c| ImportColumn { name: c.name.clone(), col_type: c.col_type.clone(), date_format: None })
                .collect(),
        };
        model::import_parsed(conn, &spec, parsed)?
    };
    if preview.matched_table_id.is_some() {
        analysis::note_taxonomy_changed(conn, &batch.table.id)?;
    }
    Ok(DocTableImportResult {
        table_id: batch.table.id,
        name: batch.table.name,
        row_count: batch.table.row_count,
        duplicate_skipped: batch.rows_duplicate,
    })
}

pub fn rename_doc_table(conn: &Connection, table_id: &str, name: &str) -> AppResult<DocTableSummary> {
    let table = model::rename_table(conn, table_id, name)?;
    to_summary(conn, &table)
}

pub fn delete_doc_table(conn: &Connection, table_id: &str) -> AppResult<()> {
    if analysis::is_referenced(conn, table_id)? {
        return Err(AppError::new("in_use", "มีตาราง Analysis ใช้ตารางนี้อยู่ — ลบตาราง Analysis ก่อน"));
    }
    model::delete_table(conn, table_id)
}

pub fn set_doc_key_column(conn: &Connection, table_id: &str, column: Option<&str>) -> AppResult<DocTableSummary> {
    let table = model::set_key_column(conn, table_id, column)?;
    to_summary(conn, &table)
}

pub fn move_doc_table(conn: &Connection, table_id: &str, x: f64, y: f64, collapsed: bool) -> AppResult<DocTableSummary> {
    let table = model::set_table_box(conn, table_id, x, y, collapsed)?;
    to_summary(conn, &table)
}

pub fn list_relationships(conn: &Connection) -> AppResult<Vec<DocRelationship>> {
    Ok(model::list_relationships(conn)?.iter().map(to_rel).collect())
}

pub fn create_relationship(conn: &Connection, rel: &RelationshipInput) -> AppResult<DocRelationship> {
    let created = model::create_relationship(conn, rel.from_table.trim(), rel.from_col.trim(), rel.to_table.trim(), rel.to_col.trim())?;
    let created = if let Some(card) = rel.cardinality.as_deref() {
        model::update_relationship(conn, &created.id, Some(card_in(card)?), rel.active)?
    } else if let Some(active) = rel.active {
        model::update_relationship(conn, &created.id, None, Some(active))?
    } else {
        created
    };
    Ok(to_rel(&created))
}

pub fn update_relationship(conn: &Connection, id: &str, patch: &RelationshipPatch) -> AppResult<DocRelationship> {
    let card = match patch.cardinality.as_deref() {
        Some(c) => Some(card_in(c)?),
        None => None,
    };
    Ok(to_rel(&model::update_relationship(conn, id, card, patch.active)?))
}

pub fn delete_relationship(conn: &Connection, id: &str) -> AppResult<()> {
    model::delete_relationship(conn, id)
}

struct Join {
    alias: String,
    phys: String,
    left: String,
    right: String,
    col: String,
    out_name: String,
}

pub fn query_doc_table(conn: &Connection, q: &DocTableQuery) -> AppResult<DocTablePage> {
    let table = model::find_table(conn, &q.table_id)?;
    let summary = to_summary(conn, &table)?;
    let wanted: Vec<String> = match q.columns.as_ref().filter(|c| !c.is_empty()) {
        Some(cols) => cols.clone(),
        None => summary.columns.iter().map(|c| c.name.clone()).collect(),
    };
    let base_names: HashSet<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    let rels = model::list_relationships(conn)?;
    let mut joins: Vec<Join> = Vec::new();
    let mut out_cols: Vec<DocColumn> = Vec::new();
    for name in &wanted {
        if let Some(col) = summary.columns.iter().find(|c| c.name == *name) {
            out_cols.push(col.clone());
            continue;
        }
        if let Some((other, left, right, col_name)) = find_join(&table, name, &rels, conn)? {
            let alias = format!("j{}", joins.len() + 1);
            let kind = other.columns.iter().find(|c| c.name == col_name).map(|c| ui_col_kind(&c.col_type)).unwrap_or_else(|| "text".into());
            joins.push(Join {
                alias: alias.clone(),
                phys: model::physical_name(&other.id)?,
                left: left.to_string(),
                right: right.to_string(),
                col: col_name.to_string(),
                out_name: name.clone(),
            });
            out_cols.push(DocColumn { name: name.clone(), kind, key: false });
            let _ = alias;
        } else if !base_names.contains(name.as_str()) {
            out_cols.push(DocColumn { name: name.clone(), kind: "text".into(), key: false });
        }
    }
    if out_cols.is_empty() {
        return Ok(DocTablePage { total: 0, columns: Vec::new(), rows: Vec::new() });
    }
    let base = model::quote_ident(&model::physical_name(&table.id)?);
    let mut from = format!("{base} AS b");
    for j in &joins {
        from.push_str(&format!(
            " LEFT JOIN {} AS {} ON b.{} = {}.{}",
            model::quote_ident(&j.phys),
            j.alias,
            model::quote_ident(&j.left),
            j.alias,
            model::quote_ident(&j.right)
        ));
    }
    let mut select = Vec::new();
    for col in &out_cols {
        if let Some(j) = joins.iter().find(|j| j.out_name == col.name) {
            select.push(format!("{}.{} AS {}", j.alias, model::quote_ident(&j.col), model::quote_ident(&col.name)));
        } else if base_names.contains(col.name.as_str()) {
            select.push(format!("b.{}", model::quote_ident(&col.name)));
        } else {
            select.push(format!("'' AS {}", model::quote_ident(&col.name)));
        }
    }
    let mut where_sql = String::new();
    let mut args: Vec<String> = Vec::new();
    if let Some(term) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let term = term.chars().take(200).collect::<String>();
        let mut parts = Vec::new();
        for expr in &select {
            let expr = expr.split(" AS ").next().unwrap_or(expr);
            parts.push(format!("CAST({expr} AS TEXT) LIKE ? ESCAPE '\\'"));
            args.push(like_pat(&term));
        }
        if !parts.is_empty() {
            where_sql = format!(" WHERE ({})", parts.join(" OR "));
        }
    }
    let count_sql = format!("SELECT COUNT(*) FROM {from}{where_sql}");
    let total: i64 = conn.query_row(&count_sql, rusqlite::params_from_iter(args.iter()), |r| r.get(0))?;
    let limit = if q.limit <= 0 { 80 } else { q.limit.min(500) };
    let offset = q.offset.max(0);
    let page_sql = format!(
        "SELECT {} FROM {from}{where_sql} ORDER BY b._row LIMIT ? OFFSET ?",
        select.join(", ")
    );
    let mut stmt = conn.prepare(&page_sql)?;
    let mut bound: Vec<rusqlite::types::Value> = args.into_iter().map(rusqlite::types::Value::Text).collect();
    bound.push(rusqlite::types::Value::Integer(limit));
    bound.push(rusqlite::types::Value::Integer(offset));
    let mut rows_q = stmt.query(rusqlite::params_from_iter(bound.iter()))?;
    let mut rows = Vec::new();
    while let Some(r) = rows_q.next()? {
        let mut map = serde_json::Map::new();
        for (i, col) in out_cols.iter().enumerate() {
            let cell = r.get::<_, Option<String>>(i)?.unwrap_or_default();
            map.insert(col.name.clone(), serde_json::Value::String(cell));
        }
        rows.push(map);
    }
    Ok(DocTablePage { total, columns: out_cols, rows })
}

fn like_pat(term: &str) -> String {
    let mut s = String::from('%');
    for c in term.chars() {
        if c == '%' || c == '_' || c == '\\' {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('%');
    s
}

fn find_join<'a>(
    base: &'a DocTable,
    requested: &str,
    rels: &'a [model::RelationshipDto],
    conn: &'a Connection,
) -> AppResult<Option<(DocTable, String, String, String)>> {
    let (other_name, col_name) = if let Some((table, col)) = requested.split_once('.') {
        if model::list_tables(conn)?.iter().any(|t| t.name == table) {
            (Some(table.to_string()), col.to_string())
        } else {
            (None, requested.to_string())
        }
    } else {
        (None, requested.to_string())
    };
    for rel in rels.iter().filter(|r| r.active) {
        let (other_id, left, right) = if rel.from_table == base.id {
            (rel.to_table.clone(), rel.from_col.clone(), rel.to_col.clone())
        } else if rel.to_table == base.id {
            (rel.from_table.clone(), rel.to_col.clone(), rel.from_col.clone())
        } else {
            continue;
        };
        let other = model::find_table(conn, &other_id)?;
        if other_name.as_ref().is_some_and(|n| &other.name != n && &other.id != n) {
            continue;
        }
        if other.columns.iter().any(|c| c.name == col_name) {
            return Ok(Some((other, left, right, col_name)));
        }
    }
    Ok(None)
}

pub fn resolve_pair(conn: &Connection, from: &str, from_col: &str, to: &str, to_col: &str) -> AppResult<(String, String, String, String)> {
    let a = model::find_table(conn, from)?;
    let b = model::find_table(conn, to)?;
    if !a.columns.iter().any(|c| c.name == from_col) || !b.columns.iter().any(|c| c.name == to_col) {
        return Err(AppError::new("no_column", "ไม่พบคอลัมน์ของเส้นเชื่อม"));
    }
    Ok((a.id, from_col.to_string(), b.id, to_col.to_string()))
}

/// Shared column name between two tables, if there is exactly one obvious pair.
pub fn shared_column(a: &DocTable, b: &DocTable) -> Option<(String, String)> {
    let mut hits = Vec::new();
    for c in &a.columns {
        if b.columns.iter().any(|o| o.name.eq_ignore_ascii_case(&c.name)) {
            let other = b.columns.iter().find(|o| o.name.eq_ignore_ascii_case(&c.name)).unwrap();
            hits.push((c.name.clone(), other.name.clone()));
        }
    }
    if hits.len() == 1 {
        hits.pop()
    } else {
        None
    }
}
