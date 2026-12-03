//! Report pages, visuals, and the v2 pivot (SPEC_v2 §6).
//! Week buckets are ISO weeks (Monday, `%G-W%V`) so a week can cross a month and a year.
//! Subtotals are SQL group-bys at each prefix, so count-distinct and average are not sums of children.

use super::model::{self, DocTable};
use crate::errors::{AppError, AppResult};
use rusqlite::{types::Value as SqlValue, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const VISUAL_TYPES: &[&str] = &["pivot", "table", "bar", "stacked_bar", "line", "donut", "card", "slicer"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportPage {
    pub id: String,
    pub name: String,
    pub sort: i64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportVisual {
    pub id: String,
    pub page_id: String,
    #[serde(rename = "type")]
    pub visual_type: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub fields_json: Value,
    pub format_json: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportVisualInput {
    pub page_id: String,
    #[serde(rename = "type")]
    pub visual_type: String,
    #[serde(default)]
    pub title: Option<String>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub fields_json: Option<Value>,
    #[serde(default)]
    pub format_json: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReportVisualPatch {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, rename = "type")]
    pub visual_type: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub fields_json: Option<Value>,
    #[serde(default)]
    pub format_json: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotDim {
    pub column: String,
    #[serde(default)]
    pub table_id: Option<String>,
    /// day | week | month | quarter | year
    #[serde(default)]
    pub bucket: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotMeasure {
    #[serde(default)]
    pub column: String,
    #[serde(default)]
    pub agg: String,
    #[serde(default)]
    pub show_as: String,
    #[serde(default)]
    pub table_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotFilter {
    pub column: String,
    #[serde(default)]
    pub table_id: Option<String>,
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotQueryV2 {
    pub table_id: String,
    #[serde(default)]
    pub rows: Vec<PivotDim>,
    #[serde(default)]
    pub cols: Vec<PivotDim>,
    #[serde(default)]
    pub values: Vec<PivotMeasure>,
    #[serde(default)]
    pub filters: Vec<PivotFilter>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotNodeV2 {
    pub key: String,
    pub values: Vec<f64>,
    pub totals: Vec<f64>,
    pub children: Vec<PivotNodeV2>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotV2Result {
    pub col_keys: Vec<Vec<String>>,
    pub measures: Vec<String>,
    pub rows: Vec<PivotNodeV2>,
    pub col_totals: Vec<Vec<f64>>,
    pub grand: Vec<f64>,
}

#[derive(Clone)]
struct DimExpr {
    sql: String,
    bucket: String,
}

#[derive(Clone, Copy)]
enum Agg {
    Count,
    Distinct,
    Sum,
    Avg,
}

#[derive(Clone, Copy)]
enum Show {
    Number,
    PctRow,
    PctCol,
    PctGrand,
}

struct Meas {
    label: String,
    agg: Agg,
    show: Show,
    /// Two SELECT slots for Avg (sum, count); one otherwise.
    slots: usize,
    select_sql: String,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn parse_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Object(serde_json::Map::new()))
}

fn finite(n: f64, code: &str) -> AppResult<f64> {
    if n.is_finite() && (-1.0e7..1.0e7).contains(&n) {
        Ok(n)
    } else {
        Err(AppError::new(code, "ตำแหน่งหรือขนาดไม่ถูกต้อง"))
    }
}

fn check_type(ty: &str) -> AppResult<()> {
    if VISUAL_TYPES.contains(&ty) {
        Ok(())
    } else {
        Err(AppError::new("bad_visual", "ชนิดวิชวลไม่รู้จัก"))
    }
}

pub fn list_pages(conn: &Connection) -> AppResult<Vec<ReportPage>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, sort, w, h FROM report_pages ORDER BY COALESCE(sort, 0), name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ReportPage {
            id: r.get(0)?,
            name: r.get::<_, Option<String>>(1)?.unwrap_or_else(|| "หน้า".into()),
            sort: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            width: r.get::<_, Option<f64>>(3)?.unwrap_or(1280.0),
            height: r.get::<_, Option<f64>>(4)?.unwrap_or(720.0),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn create_page(conn: &Connection, name: &str) -> AppResult<ReportPage> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if name.is_empty() {
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM report_pages", [], |r| r.get(0))?;
        format!("หน้า {}", n + 1)
    } else {
        name.chars().take(80).collect()
    };
    let sort: i64 = conn.query_row("SELECT COALESCE(MAX(sort), -1) + 1 FROM report_pages", [], |r| r.get(0))?;
    let id = new_id();
    conn.execute(
        "INSERT INTO report_pages(id, name, sort, x, y, w, h) VALUES (?1, ?2, ?3, 48, ?4, 1280, 720)",
        rusqlite::params![id, name, sort, 48.0 + sort as f64 * 40.0],
    )?;
    Ok(ReportPage { id, name, sort, width: 1280.0, height: 720.0 })
}

fn map_visual(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReportVisual> {
    Ok(ReportVisual {
        id: r.get(0)?,
        page_id: r.get(1)?,
        visual_type: r.get(2)?,
        title: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        x: r.get::<_, Option<f64>>(4)?.unwrap_or(48.0),
        y: r.get::<_, Option<f64>>(5)?.unwrap_or(48.0),
        w: r.get::<_, Option<f64>>(6)?.unwrap_or(480.0),
        h: r.get::<_, Option<f64>>(7)?.unwrap_or(320.0),
        fields_json: parse_json(&r.get::<_, Option<String>>(8)?.unwrap_or_else(|| "{}".into())),
        format_json: parse_json(&r.get::<_, Option<String>>(9)?.unwrap_or_else(|| "{}".into())),
    })
}

const VIS_SQL: &str = "SELECT id, page_id, type, title, x, y, w, h, fields_json, format_json FROM visuals";

pub fn list_visuals(conn: &Connection, page_id: &str) -> AppResult<Vec<ReportVisual>> {
    let mut stmt = conn.prepare(&format!("{VIS_SQL} WHERE page_id = ?1 ORDER BY COALESCE(z, 0), id"))?;
    let rows = stmt.query_map([page_id], map_visual)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn require_page(conn: &Connection, id: &str) -> AppResult<()> {
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM report_pages WHERE id = ?1", [id], |r| r.get(0))?;
    if n == 0 {
        Err(AppError::new("not_found", "ไม่พบหน้ารายงาน"))
    } else {
        Ok(())
    }
}

fn require_visual(conn: &Connection, id: &str) -> AppResult<ReportVisual> {
    let mut stmt = conn.prepare(&format!("{VIS_SQL} WHERE id = ?1"))?;
    let mut rows = stmt.query_map([id], map_visual)?;
    rows.next().transpose()?.ok_or_else(|| AppError::new("not_found", "ไม่พบวิชวล"))
}

pub fn create_visual(conn: &Connection, input: &ReportVisualInput) -> AppResult<ReportVisual> {
    require_page(conn, &input.page_id)?;
    check_type(&input.visual_type)?;
    let x = finite(input.x, "bad_box")?;
    let y = finite(input.y, "bad_box")?;
    let w = finite(input.w, "bad_box")?;
    let h = finite(input.h, "bad_box")?;
    if w <= 0.0 || h <= 0.0 {
        return Err(AppError::new("bad_box", "ขนาดวิชวลต้องมากกว่า 0"));
    }
    let id = new_id();
    let z: i64 = conn.query_row("SELECT COALESCE(MAX(z), 0) + 1 FROM visuals WHERE page_id = ?1", [&input.page_id], |r| r.get(0))?;
    let title = input.title.clone().unwrap_or_else(|| input.visual_type.clone());
    let fields = input.fields_json.clone().unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let format = input.format_json.clone().unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    conn.execute(
        "INSERT INTO visuals(id, page_id, type, title, x, y, w, h, z, fields_json, format_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![id, input.page_id, input.visual_type, title, x, y, w, h, z, fields.to_string(), format.to_string()],
    )?;
    require_visual(conn, &id)
}

pub fn update_visual(conn: &Connection, id: &str, patch: &ReportVisualPatch) -> AppResult<ReportVisual> {
    let cur = require_visual(conn, id)?;
    let title = patch.title.clone().unwrap_or(cur.title);
    let visual_type = if let Some(t) = patch.visual_type.as_deref() {
        check_type(t)?;
        t.to_string()
    } else {
        cur.visual_type
    };
    let x = finite(patch.x.unwrap_or(cur.x), "bad_box")?;
    let y = finite(patch.y.unwrap_or(cur.y), "bad_box")?;
    let w = finite(patch.w.unwrap_or(cur.w), "bad_box")?;
    let h = finite(patch.h.unwrap_or(cur.h), "bad_box")?;
    if w <= 0.0 || h <= 0.0 {
        return Err(AppError::new("bad_box", "ขนาดวิชวลต้องมากกว่า 0"));
    }
    let fields = patch.fields_json.clone().unwrap_or(cur.fields_json);
    let format = patch.format_json.clone().unwrap_or(cur.format_json);
    conn.execute(
        "UPDATE visuals SET title = ?1, type = ?2, x = ?3, y = ?4, w = ?5, h = ?6, fields_json = ?7, format_json = ?8 WHERE id = ?9",
        rusqlite::params![title, visual_type, x, y, w, h, fields.to_string(), format.to_string(), id],
    )?;
    require_visual(conn, id)
}

pub fn delete_visual(conn: &Connection, id: &str) -> AppResult<()> {
    let n = conn.execute("DELETE FROM visuals WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(AppError::new("not_found", "ไม่พบวิชวล"));
    }
    Ok(())
}

pub fn update_visual_fields(conn: &Connection, id: &str, fields: &Value) -> AppResult<ReportVisual> {
    update_visual(conn, id, &ReportVisualPatch { fields_json: Some(fields.clone()), ..ReportVisualPatch::default() })
}

pub fn update_visual_format(conn: &Connection, id: &str, format: &Value) -> AppResult<ReportVisual> {
    update_visual(conn, id, &ReportVisualPatch { format_json: Some(format.clone()), ..ReportVisualPatch::default() })
}

pub fn move_resize_visual(conn: &Connection, id: &str, x: f64, y: f64, w: f64, h: f64) -> AppResult<ReportVisual> {
    update_visual(conn, id, &ReportVisualPatch { x: Some(x), y: Some(y), w: Some(w), h: Some(h), ..ReportVisualPatch::default() })
}

pub fn arrange_page(conn: &Connection, page_id: &str, items: &[Value]) -> AppResult<Vec<ReportVisual>> {
    require_page(conn, page_id)?;
    for item in items {
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let vis = require_visual(conn, id)?;
        if vis.page_id != page_id {
            return Err(AppError::new("wrong_page", "วิชวลไม่ได้อยู่ในหน้านี้"));
        }
        let num = |k: &str, cur: f64| item.get(k).and_then(|v| v.as_f64()).unwrap_or(cur);
        move_resize_visual(conn, id, num("x", vis.x), num("y", vis.y), num("w", vis.w), num("h", vis.h))?;
    }
    list_visuals(conn, page_id)
}

fn col_sql(table: &DocTable, alias: &str, column: &str) -> AppResult<String> {
    if !table.columns.iter().any(|c| c.name == column) && column != "_source" && column != "_confidence" {
        return Err(AppError::new("no_column", format!("ไม่พบคอลัมน์ {column}")));
    }
    Ok(format!("{alias}.{}", model::quote_ident(column)))
}

/// SQL for the `YYYY-MM-DD` part of a date cell, or NULL. Reads ISO (`2026-11-25…`) and the
/// day-first form exported by Thai systems (`25/11/2026 13:11:25`, `5/1/2569`, พ.ศ. → ค.ศ.).
fn iso_day_sql(raw: &str) -> String {
    let s = format!("trim(CAST({raw} AS TEXT))");
    let rest = format!("substr({s}, instr({s}, '/') + 1)");
    let d = format!("CAST(substr({s}, 1, instr({s}, '/') - 1) AS INTEGER)");
    let m = format!("CAST(substr({rest}, 1, instr({rest}, '/') - 1) AS INTEGER)");
    let y = format!("CAST(substr({rest}, instr({rest}, '/') + 1, 4) AS INTEGER)");
    format!(
        "CASE WHEN {s} GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]*' THEN substr({s}, 1, 10) WHEN {s} GLOB '[0-9]*/[0-9]*/[0-9][0-9][0-9][0-9]*' THEN printf('%04d-%02d-%02d', {y} - CASE WHEN {y} > 2400 THEN 543 ELSE 0 END, {m}, {d}) ELSE NULL END"
    )
}

fn dim_sql(base: &DocTable, joins: &[(String, DocTable)], dim: &PivotDim) -> AppResult<DimExpr> {
    let (alias, table) = locate(base, joins, dim.table_id.as_deref(), &dim.column)?;
    let raw = col_sql(table, &alias, &dim.column)?;
    let bucket = dim.bucket.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    let sql = if bucket.is_empty() {
        format!("COALESCE({raw}, '')")
    } else {
        let day = format!("date({})", iso_day_sql(&raw));
        let expr = match bucket.as_str() {
            "day" => day,
            "week" => format!("CASE WHEN {day} IS NULL THEN '' ELSE strftime('%G', {day}) || '-W' || strftime('%V', {day}) END"),
            "month" => format!("COALESCE(strftime('%Y-%m', {day}), '')"),
            "quarter" => format!(
                "CASE WHEN {day} IS NULL THEN '' ELSE strftime('%Y', {day}) || '-Q' || ((CAST(strftime('%m', {day}) AS INTEGER) + 2) / 3) END"
            ),
            "year" => format!("COALESCE(strftime('%Y', {day}), '')"),
            _ => return Err(AppError::new("bad_bucket", "การจัดกลุ่มวันที่ต้องเป็น วัน สัปดาห์ เดือน ไตรมาส หรือ ปี")),
        };
        expr
    };
    Ok(DimExpr { sql, bucket })
}

fn locate<'a>(base: &'a DocTable, joins: &'a [(String, DocTable)], table_id: Option<&str>, column: &str) -> AppResult<(String, &'a DocTable)> {
    if let Some(id) = table_id.filter(|s| !s.is_empty()) {
        if id == base.id || id.eq_ignore_ascii_case(&base.name) {
            return Ok(("b".into(), base));
        }
        if let Some((alias, table)) = joins.iter().find(|(_, t)| t.id == id || t.name.eq_ignore_ascii_case(id)) {
            return Ok((alias.clone(), table));
        }
        return Err(AppError::new("no_join", format!("ไม่มีเส้นเชื่อมไปยังตาราง {id}")));
    }
    if base.columns.iter().any(|c| c.name == column) || column == "_source" || column == "_confidence" {
        return Ok(("b".into(), base));
    }
    for (alias, table) in joins {
        if table.columns.iter().any(|c| c.name == column) {
            return Ok((alias.clone(), table));
        }
    }
    Err(AppError::new("no_column", format!("ไม่พบคอลัมน์ {column}")))
}

/// Join each other table along the model's lines (up to 3 hops, plus Analysis ↔ source), taking
/// ONE matching row per hop so a many-side match never counts a base row twice.
fn build_joins(conn: &Connection, base: &DocTable, ids: &[String]) -> AppResult<(String, Vec<(String, DocTable)>)> {
    let edges = super::tables::model_edges(conn)?;
    let mut joins: Vec<(String, DocTable)> = Vec::new();
    let mut by_path: Vec<(String, String)> = Vec::new();
    let mut from = format!("{} AS b", model::quote_ident(&model::physical_name(&base.id)?));
    for id in ids {
        if id == &base.id || id.eq_ignore_ascii_case(&base.name) {
            continue;
        }
        if joins.iter().any(|(_, t)| t.id == *id || t.name.eq_ignore_ascii_case(id)) {
            continue;
        }
        let other = model::find_table(conn, id)?;
        let Some(path) = super::tables::path_to(&edges, &base.id, &other.id) else {
            return Err(AppError::new("no_join", format!("ไม่มีเส้นเชื่อมที่เปิดอยู่ไปยัง {} — ลากเส้นในหน้าโมเดลก่อน", other.name)));
        };
        let mut prev = "b".to_string();
        let mut key = String::new();
        for e in &path {
            key.push_str(&e.to);
            key.push('>');
            if let Some((_, a)) = by_path.iter().find(|(k, _)| *k == key) {
                prev = a.clone();
                continue;
            }
            let alias = format!("j{}", by_path.len() + 1);
            let phys = model::quote_ident(&model::physical_name(&e.to)?);
            from.push_str(&format!(
                " LEFT JOIN {phys} AS {alias} ON {alias}._row = (SELECT MIN(x._row) FROM {phys} AS x WHERE x.{} = {prev}.{})",
                model::quote_ident(&e.to_col),
                model::quote_ident(&e.from_col)
            ));
            by_path.push((key.clone(), alias.clone()));
            if e.to == other.id {
                joins.push((alias.clone(), other.clone()));
            } else if !joins.iter().any(|(_, t)| t.id == e.to) {
                joins.push((alias.clone(), model::find_table(conn, &e.to)?));
            }
            prev = alias;
        }
        if !joins.iter().any(|(_, t)| t.id == other.id) {
            joins.push((prev, other));
        }
    }
    Ok((from, joins))
}

fn parse_agg(s: &str) -> AppResult<Agg> {
    match s.trim().to_ascii_lowercase().as_str() {
        "" | "count" | "นับ" => Ok(Agg::Count),
        "count_distinct" | "countdistinct" | "distinct" | "นับไม่ซ้ำ" => Ok(Agg::Distinct),
        "sum" | "ผลรวม" => Ok(Agg::Sum),
        "avg" | "average" | "เฉลี่ย" => Ok(Agg::Avg),
        _ => Err(AppError::new("bad_agg", "ค่าที่รวมได้คือ นับ นับไม่ซ้ำ ผลรวม หรือเฉลี่ย")),
    }
}

fn parse_show(s: &str) -> AppResult<Show> {
    match s.trim().to_ascii_lowercase().as_str() {
        "" | "number" | "value" | "ตัวเลข" => Ok(Show::Number),
        "pct_row" | "pctrow" | "%row" | "row" => Ok(Show::PctRow),
        "pct_col" | "pctcol" | "%col" | "col" | "column" => Ok(Show::PctCol),
        "pct_grand" | "pctgrand" | "%grand" | "grand" | "total" => Ok(Show::PctGrand),
        _ => Err(AppError::new("bad_show", "การแสดงผลต้องเป็นตัวเลข % ของแถว % ของคอลัมน์ หรือ % ของทั้งหมด")),
    }
}

fn num_expr(raw: &str) -> String {
    format!("CAST(REPLACE(TRIM(COALESCE({raw}, '')), ',', '') AS REAL)")
}

fn measures_of(base: &DocTable, joins: &[(String, DocTable)], values: &[PivotMeasure]) -> AppResult<Vec<Meas>> {
    let values = if values.is_empty() {
        vec![PivotMeasure { column: String::new(), agg: "count".into(), show_as: String::new(), table_id: None }]
    } else {
        values.to_vec()
    };
    let mut out = Vec::new();
    for v in &values {
        let agg = parse_agg(&v.agg)?;
        let show = parse_show(&v.show_as)?;
        let (label, slots, select_sql) = match agg {
            Agg::Count => ("นับ".into(), 1, "COUNT(*)".into()),
            Agg::Distinct | Agg::Sum | Agg::Avg => {
                if v.column.trim().is_empty() {
                    return Err(AppError::new("bad_agg", "ผลรวม เฉลี่ย และนับไม่ซ้ำต้องระบุคอลัมน์"));
                }
                let (alias, table) = locate(base, joins, v.table_id.as_deref(), &v.column)?;
                let raw = col_sql(table, &alias, &v.column)?;
                match agg {
                    Agg::Distinct => (format!("นับไม่ซ้ำ {}", v.column), 1, format!("COUNT(DISTINCT COALESCE({raw}, ''))")),
                    Agg::Sum => (format!("ผลรวม {}", v.column), 1, format!("COALESCE(SUM({}), 0)", num_expr(&raw))),
                    Agg::Avg => (
                        format!("เฉลี่ย {}", v.column),
                        2,
                        format!(
                            "COALESCE(SUM({num}), 0), SUM(CASE WHEN TRIM(COALESCE({raw}, '')) = '' THEN 0 ELSE 1 END)",
                            num = num_expr(&raw)
                        ),
                    ),
                    Agg::Count => unreachable!(),
                }
            }
        };
        out.push(Meas { label, agg, show, slots, select_sql });
    }
    Ok(out)
}

fn sql_num(row: &rusqlite::Row<'_>, idx: usize) -> f64 {
    match row.get::<_, SqlValue>(idx) {
        Ok(SqlValue::Integer(n)) => n as f64,
        Ok(SqlValue::Real(n)) => n,
        Ok(SqlValue::Text(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn round6(n: f64) -> f64 {
    if !n.is_finite() {
        0.0
    } else {
        (n * 1e6).round() / 1e6
    }
}

fn show_value(show: Show, raw: f64, row_total: f64, col_total: f64, grand: f64) -> f64 {
    let pct = |num: f64, den: f64| if den == 0.0 { 0.0 } else { num / den * 100.0 };
    round6(match show {
        Show::Number => raw,
        Show::PctRow => pct(raw, row_total),
        Show::PctCol => pct(raw, col_total),
        Show::PctGrand => pct(raw, grand),
    })
}

type Key = Vec<String>;

pub fn pivot_query_v2(conn: &Connection, q: &PivotQueryV2) -> AppResult<PivotV2Result> {
    if q.rows.len() + q.cols.len() > 6 {
        return Err(AppError::new("too_many_fields", "แถวและคอลัมน์รวมกันได้ไม่เกิน 6 ชั้น"));
    }
    let base = model::find_table(conn, &q.table_id)?;
    let mut extra_ids = Vec::new();
    for dim in q.rows.iter().chain(q.cols.iter()) {
        if let Some(id) = dim.table_id.as_ref().filter(|s| !s.is_empty()) {
            extra_ids.push(id.clone());
        }
    }
    for f in &q.filters {
        if let Some(id) = f.table_id.as_ref().filter(|s| !s.is_empty()) {
            extra_ids.push(id.clone());
        }
    }
    let (from_sql, joins) = build_joins(conn, &base, &extra_ids)?;
    let row_dims: Vec<DimExpr> = q.rows.iter().map(|d| dim_sql(&base, &joins, d)).collect::<AppResult<_>>()?;
    let col_dims: Vec<DimExpr> = q.cols.iter().map(|d| dim_sql(&base, &joins, d)).collect::<AppResult<_>>()?;
    let measures = measures_of(&base, &joins, &q.values)?;
    let mut where_sql = String::from("1=1");
    let mut params = Vec::new();
    for f in &q.filters {
        if f.values.is_empty() {
            continue;
        }
        let expr = dim_sql(&base, &joins, &PivotDim { column: f.column.clone(), table_id: f.table_id.clone(), bucket: None })?;
        let mut parts = Vec::new();
        for v in &f.values {
            let v = if v == "(ว่าง)" { "" } else { v.as_str() };
            parts.push(format!("{} = ?", expr.sql));
            params.push(v.to_string());
        }
        where_sql.push_str(&format!(" AND ({})", parts.join(" OR ")));
    }

    // prefix key → measure raw values (avg already divided)
    let mut cells: BTreeMap<(Key, Key), Vec<f64>> = BTreeMap::new();
    let mut finest_rows: Vec<Key> = Vec::new();
    let mut finest_cols: Vec<Key> = Vec::new();
    for rd in 0..=row_dims.len() {
        for cd in 0..=col_dims.len() {
            let dims: Vec<&DimExpr> = row_dims.iter().take(rd).chain(col_dims.iter().take(cd)).collect();
            let mut select = dims.iter().map(|d| d.sql.clone()).collect::<Vec<_>>();
            for m in &measures {
                select.push(m.select_sql.clone());
            }
            let group = if dims.is_empty() { String::new() } else { format!(" GROUP BY {}", (1..=dims.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(", ")) };
            let sql = format!("SELECT {} FROM {from_sql} WHERE {where_sql}{group}", select.join(", "));
            let mut stmt = conn.prepare(&sql)?;
            let mut qrows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
            while let Some(row) = qrows.next()? {
                let mut key_r = Vec::new();
                let mut key_c = Vec::new();
                for i in 0..rd {
                    key_r.push(display_key(&row.get::<_, String>(i).unwrap_or_default()));
                }
                for i in 0..cd {
                    key_c.push(display_key(&row.get::<_, String>(rd + i).unwrap_or_default()));
                }
                let mut vals = Vec::with_capacity(measures.len());
                let mut idx = dims.len();
                for m in &measures {
                    let raw = match m.agg {
                        Agg::Avg => {
                            let sum = sql_num(row, idx);
                            let n = sql_num(row, idx + 1);
                            if n == 0.0 { 0.0 } else { sum / n }
                        }
                        _ => sql_num(row, idx),
                    };
                    vals.push(raw);
                    idx += m.slots;
                }
                if rd == row_dims.len() && !key_r.is_empty() && !finest_rows.contains(&key_r) {
                    finest_rows.push(key_r.clone());
                }
                if cd == col_dims.len() && !key_c.is_empty() && !finest_cols.contains(&key_c) {
                    finest_cols.push(key_c.clone());
                }
                cells.insert((key_r, key_c), vals);
            }
        }
    }
    sort_keys(&mut finest_rows, &row_dims);
    sort_keys(&mut finest_cols, &col_dims);
    let col_keys = if col_dims.is_empty() { vec![vec!["รวม".into()]] } else { finest_cols };
    let nmeas = measures.len();
    let grand_raw = cells.get(&(Vec::new(), Vec::new())).cloned().unwrap_or_else(|| vec![0.0; nmeas]);
    let mut col_totals_raw = Vec::new();
    for ck in &col_keys {
        let key = if col_dims.is_empty() { Vec::new() } else { ck.clone() };
        col_totals_raw.push(cells.get(&(Vec::new(), key)).cloned().unwrap_or_else(|| vec![0.0; nmeas]));
    }
    let rows = build_tree(&finest_rows, &[], &cells, &col_keys, col_dims.is_empty(), &measures, &grand_raw, &col_totals_raw, &row_dims);
    let col_totals = col_totals_raw
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            measures
                .iter()
                .enumerate()
                .map(|(m, meas)| show_value(meas.show, raw[m], grand_raw[m], col_totals_raw[i][m], grand_raw[m]))
                .collect()
        })
        .collect();
    let grand = measures
        .iter()
        .enumerate()
        .map(|(m, meas)| match meas.show {
            Show::Number => round6(grand_raw[m]),
            _ => if grand_raw[m] == 0.0 { 0.0 } else { 100.0 },
        })
        .collect();
    Ok(PivotV2Result {
        col_keys,
        measures: measures.iter().map(|m| m.label.clone()).collect(),
        rows,
        col_totals,
        grand,
    })
}

fn display_key(raw: &str) -> String {
    if raw.is_empty() { "(ว่าง)".into() } else { raw.to_string() }
}

fn time_bucket(bucket: &str) -> bool {
    matches!(bucket, "day" | "week" | "month" | "quarter" | "year")
}

fn sort_keys(keys: &mut [Key], dims: &[DimExpr]) {
    let n = dims.len();
    keys.sort_by(|a, b| {
        for i in 0..n {
            let av = a.get(i).map(String::as_str).unwrap_or("");
            let bv = b.get(i).map(String::as_str).unwrap_or("");
            let ord = av.cmp(bv);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn lookup(cells: &BTreeMap<(Key, Key), Vec<f64>>, row: &[String], col: &[String], n: usize) -> Vec<f64> {
    cells.get(&(row.to_vec(), col.to_vec())).cloned().unwrap_or_else(|| vec![0.0; n])
}

#[allow(clippy::too_many_arguments)]
fn build_tree(
    full: &[Key],
    prefix: &[String],
    cells: &BTreeMap<(Key, Key), Vec<f64>>,
    col_keys: &[Key],
    cols_synthetic: bool,
    measures: &[Meas],
    grand_raw: &[f64],
    col_totals_raw: &[Vec<f64>],
    dims: &[DimExpr],
) -> Vec<PivotNodeV2> {
    if prefix.len() >= dims.len() {
        return Vec::new();
    }
    let mut child_keys = Vec::new();
    for key in full {
        if key.len() > prefix.len() && key.starts_with(prefix) {
            let next = key[prefix.len()].clone();
            if !child_keys.contains(&next) {
                child_keys.push(next);
            }
        }
    }
    if !dims.is_empty() && time_bucket(&dims[prefix.len()].bucket) {
        child_keys.sort();
    }
    let n = measures.len();
    let mut nodes = Vec::new();
    for ck in child_keys {
        let mut path = prefix.to_vec();
        path.push(ck.clone());
        let row_raw = lookup(cells, &path, &[], n);
        let mut values = Vec::new();
        for (i, col) in col_keys.iter().enumerate() {
            let col_key: &[String] = if cols_synthetic { &[] } else { col.as_slice() };
            let raw = lookup(cells, &path, col_key, n);
            for (m, meas) in measures.iter().enumerate() {
                values.push(show_value(meas.show, raw[m], row_raw[m], col_totals_raw[i][m], grand_raw[m]));
            }
        }
        let totals = measures
            .iter()
            .enumerate()
            .map(|(m, meas)| match meas.show {
                Show::Number => round6(row_raw[m]),
                Show::PctRow => if row_raw[m] == 0.0 { 0.0 } else { 100.0 },
                Show::PctCol | Show::PctGrand => show_value(Show::PctGrand, row_raw[m], row_raw[m], grand_raw[m], grand_raw[m]),
            })
            .collect();
        let children = build_tree(full, &path, cells, col_keys, cols_synthetic, measures, grand_raw, col_totals_raw, dims);
        nodes.push(PivotNodeV2 { key: ck, values, totals, children });
    }
    nodes
}

/// Top values of one column. Aggregates only — no ticket text leaves this function.
pub fn top_counts(conn: &Connection, table_id: &str, column: &str, limit: i64) -> AppResult<Vec<(String, i64)>> {
    let table = model::find_table(conn, table_id)?;
    if !table.columns.iter().any(|c| c.name == column) {
        return Err(AppError::new("no_column", format!("ไม่พบคอลัมน์ {column}")));
    }
    let phys = model::quote_ident(&model::physical_name(&table.id)?);
    let col = model::quote_ident(column);
    let lim = limit.clamp(1, 20);
    let sql = format!(
        "SELECT COALESCE(NULLIF(TRIM({col}), ''), '(ว่าง)') AS k, COUNT(*) AS n FROM {phys} GROUP BY k ORDER BY n DESC LIMIT {lim}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::schema;
    use crate::ingest::Parsed;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema::init(&c, "test").unwrap();
        c
    }

    fn import(c: &Connection) -> String {
        let headers = ["วัน", "จำนวน", "ชื่อ"];
        let rows = [
            ["2025-12-28", "10", "ก"].as_slice(),
            ["2025-12-29", "20", "ก"].as_slice(),
            ["2026-01-04", "30", "ข"].as_slice(),
        ];
        let parsed = Parsed {
            file_name: "d.csv".into(),
            sheets: vec!["CSV".into()],
            sheet: "CSV".into(),
            headers: headers.iter().map(|s| (*s).to_string()).collect(),
            rows: rows.iter().enumerate().map(|(i, r)| (i + 2, r.iter().map(|x| (*x).to_string()).collect())).collect(),
        };
        let spec = model::ImportTableSpec {
            path: "d.csv".into(),
            sheet: None,
            name: "รายวัน".into(),
            kind: "imported".into(),
            key_column: None,
            columns: vec![
                model::ImportColumn { name: "วัน".into(), col_type: "date".into(), date_format: None },
                model::ImportColumn { name: "จำนวน".into(), col_type: "number".into(), date_format: None },
                model::ImportColumn { name: "ชื่อ".into(), col_type: "text".into(), date_format: None },
            ],
        };
        model::import_parsed(c, &spec, &parsed).unwrap().table.id
    }

    #[test]
    fn day_first_dates_bucket_like_iso() {
        let c = conn();
        let one = |v: &str, b: &str| -> Option<String> {
            let sql = format!("SELECT {}", dim_sql_for_test(&format!("'{v}'"), b));
            c.query_row(&sql, [], |r| r.get::<_, Option<String>>(0)).unwrap()
        };
        assert_eq!(one("25/11/2026 13:11:25", "day").as_deref(), Some("2026-11-25"));
        assert_eq!(one("01/10/2026 09:41:41", "month").as_deref(), Some("2026-10"));
        assert_eq!(one("5/1/2569", "year").as_deref(), Some("2026"));
        assert_eq!(one("2026-11-25T08:00:00", "day").as_deref(), Some("2026-11-25"));
        assert_eq!(one("ไม่ใช่วันที่", "month").as_deref(), Some(""));
    }

    fn dim_sql_for_test(raw: &str, bucket: &str) -> String {
        let day = format!("date({})", iso_day_sql(raw));
        match bucket {
            "day" => day,
            "month" => format!("COALESCE(strftime('%Y-%m', {day}), '')"),
            _ => format!("COALESCE(strftime('%Y', {day}), '')"),
        }
    }

    #[test]
    fn week_starts_monday_and_crosses_years() {
        let c = conn();
        let id = import(&c);
        let q = PivotQueryV2 {
            table_id: id,
            rows: vec![
                PivotDim { column: "วัน".into(), table_id: None, bucket: Some("month".into()) },
                PivotDim { column: "วัน".into(), table_id: None, bucket: Some("week".into()) },
            ],
            cols: vec![],
            values: vec![
                PivotMeasure { column: String::new(), agg: "count".into(), show_as: String::new(), table_id: None },
                PivotMeasure { column: "จำนวน".into(), agg: "sum".into(), show_as: "pct_grand".into(), table_id: None },
            ],
            filters: vec![],
        };
        let p = pivot_query_v2(&c, &q).unwrap();
        assert_eq!(p.grand[0], 3.0);
        assert!((p.grand[1] - 100.0).abs() < 1e-6);
        let dec = p.rows.iter().find(|n| n.key == "2025-12").unwrap();
        assert_eq!(dec.totals[0], 2.0);
        let weeks: Vec<&str> = dec.children.iter().map(|n| n.key.as_str()).collect();
        assert!(weeks.contains(&"2025-W52"), "{weeks:?}");
        assert!(weeks.contains(&"2026-W01"), "{weeks:?}");
        let jan = p.rows.iter().find(|n| n.key == "2026-01").unwrap();
        assert_eq!(jan.children.len(), 1);
        assert_eq!(jan.children[0].key, "2026-W01");
        assert_eq!(jan.totals[0], 1.0);
    }
}
