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
    /// requested columns of tables with no line (path) to the base table
    pub unlinked: Vec<String>,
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

/// One hop of the model graph: `from.from_col = to.to_col` (`_row` / `_src_row` for the implicit
/// link between an Analysis table and its source).
#[derive(Debug, Clone)]
pub(crate) struct Edge {
    pub from: String,
    pub from_col: String,
    pub to: String,
    pub to_col: String,
}

/// Active relationships (both directions) + Analysis ↔ source table.
pub(crate) fn model_edges(conn: &Connection) -> AppResult<Vec<Edge>> {
    let mut out = Vec::new();
    for r in model::list_relationships(conn)?.into_iter().filter(|r| r.active) {
        out.push(Edge { from: r.from_table.clone(), from_col: r.from_col.clone(), to: r.to_table.clone(), to_col: r.to_col.clone() });
        out.push(Edge { from: r.to_table, from_col: r.to_col, to: r.from_table, to_col: r.from_col });
    }
    for (analysis_id, source_id) in analysis::source_links(conn)? {
        out.push(Edge { from: analysis_id.clone(), from_col: "_src_row".into(), to: source_id.clone(), to_col: "_row".into() });
        out.push(Edge { from: source_id, from_col: "_row".into(), to: analysis_id, to_col: "_src_row".into() });
    }
    Ok(out)
}

/// Shortest path base → target (at most 3 hops).
pub(crate) fn path_to(edges: &[Edge], base: &str, target: &str) -> Option<Vec<Edge>> {
    if base == target {
        return Some(Vec::new());
    }
    let mut seen: HashSet<String> = HashSet::from([base.to_string()]);
    let mut frontier: Vec<(String, Vec<Edge>)> = vec![(base.to_string(), Vec::new())];
    for _ in 0..3 {
        let mut next = Vec::new();
        for (at, path) in &frontier {
            for e in edges.iter().filter(|e| &e.from == at) {
                if !seen.insert(e.to.clone()) {
                    continue;
                }
                let mut p = path.clone();
                p.push(e.clone());
                if e.to == target {
                    return Some(p);
                }
                next.push((e.to.clone(), p));
            }
        }
        frontier = next;
    }
    None
}

/// `"<table name or id>.<column>"` → (table, column). Longest table name wins (names may contain dots).
fn split_qualified<'a>(tables: &'a [DocTable], requested: &str) -> Option<(&'a DocTable, String)> {
    tables
        .iter()
        .filter_map(|t| {
            [t.name.as_str(), t.id.as_str()]
                .into_iter()
                .find(|n| requested.len() > n.len() + 1 && requested.starts_with(n) && requested.as_bytes()[n.len()] == b'.')
                .map(|n| (t, n.len()))
        })
        .max_by_key(|(_, n)| *n)
        .map(|(t, n)| (t, requested[n + 1..].to_string()))
}

/// Rows of one table with columns of linked tables (SPEC_v2 §5). A column of another table is asked
/// for as `"<table>.<column>"`; it joins along the model's lines (up to 3 hops, plus Analysis ↔
/// source). Each hop takes ONE matching row (the first by `_row`), so the base table's rows are never
/// duplicated by a many-side match. Columns that cannot be linked come back in `unlinked`.
/// Every row of a Data-view query (same columns, joins and search) as a CSV file. UTF-8 with a
/// BOM so Excel shows Thai text. Returns the number of data rows written.
pub fn export_doc_table_csv(conn: &Connection, q: &DocTableQuery, path: &Path) -> AppResult<usize> {
    let mut wtr = csv::WriterBuilder::new().from_writer(Vec::new());
    let mut q = q.clone();
    q.offset = 0;
    q.limit = 500;
    let mut written = 0usize;
    loop {
        let page = query_doc_table(conn, &q)?;
        if q.offset == 0 {
            wtr.write_record(page.columns.iter().map(|c| c.name.as_str()))
                .map_err(|e| AppError::new("csv", e.to_string()))?;
        }
        for row in &page.rows {
            let cells = page.columns.iter().map(|c| match row.get(&c.name) {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Null) | None => String::new(),
                Some(v) => v.to_string(),
            });
            wtr.write_record(cells).map_err(|e| AppError::new("csv", e.to_string()))?;
            written += 1;
        }
        if page.rows.is_empty() || q.offset + (page.rows.len() as i64) >= page.total {
            break;
        }
        q.offset += page.rows.len() as i64;
    }
    let body = wtr.into_inner().map_err(|e| AppError::new("csv", e.to_string()))?;
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(&body);
    std::fs::write(path, bytes).map_err(|e| AppError::new("write_failed", format!("บันทึกไฟล์ไม่ได้: {e}")))?;
    Ok(written)
}

pub fn query_doc_table(conn: &Connection, q: &DocTableQuery) -> AppResult<DocTablePage> {
    let table = model::find_table(conn, &q.table_id)?;
    let summary = to_summary(conn, &table)?;
    let wanted: Vec<String> = match q.columns.as_ref().filter(|c| !c.is_empty()) {
        Some(cols) => cols.clone(),
        None => summary.columns.iter().map(|c| c.name.clone()).collect(),
    };
    let all = model::list_tables(conn)?;
    let edges = model_edges(conn)?;
    // alias per joined path (key = table ids along the path)
    let mut aliases: Vec<(String, String)> = Vec::new();
    let mut from = format!("{} AS b", model::quote_ident(&model::physical_name(&table.id)?));
    let mut out_cols: Vec<DocColumn> = Vec::new();
    let mut select: Vec<String> = Vec::new();
    let mut unlinked: Vec<String> = Vec::new();
    for name in &wanted {
        if let Some(col) = summary.columns.iter().find(|c| c.name == *name) {
            out_cols.push(col.clone());
            select.push(format!("b.{}", model::quote_ident(&col.name)));
            continue;
        }
        // "<table>.<col>", or a bare name found in a linked table (older views)
        let target = match split_qualified(&all, name) {
            Some((t, col)) if t.id == table.id => {
                if t.columns.iter().any(|c| c.name == col) {
                    out_cols.push(DocColumn { name: name.clone(), kind: ui_col_kind(&t.columns.iter().find(|c| c.name == col).map(|c| c.col_type.clone()).unwrap_or_default()), key: false });
                    select.push(format!("b.{}", model::quote_ident(&col)));
                } else {
                    unlinked.push(name.clone());
                }
                continue;
            }
            Some((t, col)) => Some((t.clone(), col)),
            None => all
                .iter()
                .filter(|t| t.id != table.id && t.columns.iter().any(|c| c.name == *name))
                .filter_map(|t| path_to(&edges, &table.id, &t.id).map(|p| (p.len(), t)))
                .min_by_key(|(n, _)| *n)
                .map(|(_, t)| (t.clone(), name.clone())),
        };
        let Some((other, col)) = target else {
            unlinked.push(name.clone());
            continue;
        };
        let Some(col_def) = other.columns.iter().find(|c| c.name == col) else {
            unlinked.push(name.clone());
            continue;
        };
        let Some(path) = path_to(&edges, &table.id, &other.id) else {
            unlinked.push(name.clone());
            continue;
        };
        let mut prev = "b".to_string();
        let mut key = String::new();
        for e in &path {
            key.push_str(&e.to);
            key.push('>');
            if let Some((_, a)) = aliases.iter().find(|(k, _)| *k == key) {
                prev = a.clone();
                continue;
            }
            let alias = format!("j{}", aliases.len() + 1);
            let phys = model::quote_ident(&model::physical_name(&e.to)?);
            from.push_str(&format!(
                " LEFT JOIN {phys} AS {alias} ON {alias}._row = (SELECT MIN(x._row) FROM {phys} AS x WHERE x.{} = {prev}.{})",
                model::quote_ident(&e.to_col),
                model::quote_ident(&e.from_col)
            ));
            aliases.push((key.clone(), alias.clone()));
            prev = alias;
        }
        out_cols.push(DocColumn { name: name.clone(), kind: ui_col_kind(&col_def.col_type), key: false });
        select.push(format!("{prev}.{}", model::quote_ident(&col)));
    }
    if out_cols.is_empty() {
        return Ok(DocTablePage { total: 0, columns: Vec::new(), rows: Vec::new(), unlinked });
    }
    let mut where_sql = String::new();
    let mut args: Vec<String> = Vec::new();
    if let Some(term) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let term = term.chars().take(200).collect::<String>();
        let mut parts = Vec::new();
        for expr in &select {
            parts.push(format!("CAST({expr} AS TEXT) LIKE ? ESCAPE '\\'"));
            args.push(like_pat(&term));
        }
        where_sql = format!(" WHERE ({})", parts.join(" OR "));
    }
    let count_sql = format!("SELECT COUNT(*) FROM {from}{where_sql}");
    let total: i64 = conn.query_row(&count_sql, rusqlite::params_from_iter(args.iter()), |r| r.get(0))?;
    let limit = if q.limit <= 0 { 80 } else { q.limit.min(500) };
    let offset = q.offset.max(0);
    let select_sql: Vec<String> = select.iter().enumerate().map(|(i, e)| format!("{e} AS c{i}")).collect();
    let page_sql = format!("SELECT {} FROM {from}{where_sql} ORDER BY b._row LIMIT ? OFFSET ?", select_sql.join(", "));
    let mut stmt = conn.prepare(&page_sql)?;
    let mut bound: Vec<rusqlite::types::Value> = args.into_iter().map(rusqlite::types::Value::Text).collect();
    bound.push(rusqlite::types::Value::Integer(limit));
    bound.push(rusqlite::types::Value::Integer(offset));
    let mut rows_q = stmt.query(rusqlite::params_from_iter(bound.iter()))?;
    let mut rows = Vec::new();
    while let Some(r) = rows_q.next()? {
        let mut map = serde_json::Map::new();
        for (i, col) in out_cols.iter().enumerate() {
            let cell: Option<String> = match r.get_ref(i)? {
                rusqlite::types::ValueRef::Null => None,
                rusqlite::types::ValueRef::Integer(n) => Some(n.to_string()),
                rusqlite::types::ValueRef::Real(f) => Some(f.to_string()),
                rusqlite::types::ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                rusqlite::types::ValueRef::Blob(_) => None,
            };
            map.insert(col.name.clone(), serde_json::Value::String(cell.unwrap_or_default()));
        }
        rows.push(map);
    }
    Ok(DocTablePage { total, columns: out_cols, rows, unlinked })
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
