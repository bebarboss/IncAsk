//! Multi-table model inside a v2 `.incask` working copy (SPEC_v2 §2, §4.1).
//! Physical rows live in `t_<id>` (`_row` INTEGER PK, `_import_id`, one TEXT column per field).

use crate::errors::{AppError, AppResult};
use crate::ingest::Parsed;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub const ONE_TO_ONE: &str = "one_to_one";
pub const ONE_TO_MANY: &str = "one_to_many";
pub const MANY_TO_ONE: &str = "many_to_one";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDto {
    pub name: String,
    pub display_name: Option<String>,
    #[serde(rename = "type")]
    pub col_type: String,
    pub date_format: Option<String>,
    pub sort: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocTable {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub key_column: Option<String>,
    pub header_signature: Option<String>,
    pub box_x: f64,
    pub box_y: f64,
    pub collapsed: bool,
    pub sort: i64,
    pub row_count: i64,
    /// Filled in step 3. Always 0 here so the canvas can render the chip later.
    pub pending_rows: i64,
    pub columns: Vec<ColumnDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableDescription {
    pub table: DocTable,
    /// Up to 5 data rows, cells aligned with `table.columns`.
    pub sample_rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnPreview {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: String,
    pub samples: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableFilePreview {
    pub file_name: String,
    pub sheets: Vec<String>,
    pub sheet: String,
    pub columns: Vec<ColumnPreview>,
    pub header_signature: String,
    pub data_rows: i64,
    pub matched_table_id: Option<String>,
    pub suggested_name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: String,
    #[serde(default)]
    pub date_format: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTableSpec {
    pub path: String,
    pub sheet: Option<String>,
    pub name: String,
    pub kind: String,
    pub key_column: Option<String>,
    #[serde(default)]
    pub columns: Vec<ImportColumn>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowBatch {
    pub table: DocTable,
    pub rows_new: i64,
    pub rows_duplicate: i64,
    pub rows_invalid: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipDto {
    pub id: String,
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
    pub cardinality: String,
    pub match_rate: Option<f64>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedBatch {
    #[serde(flatten)]
    pub batch: RowBatch,
    pub session: super::session::FileSessionDto,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTable {
    pub table: DocTable,
    pub session: super::session::FileSessionDto,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRelationship {
    pub relationship: RelationshipDto,
    pub session: super::session::FileSessionDto,
}

struct Meta {
    id: String,
    name: String,
    kind: String,
    key_column: Option<String>,
    header_signature: Option<String>,
    box_x: f64,
    box_y: f64,
    collapsed: bool,
    sort: i64,
}

struct PlanCol {
    name: String,
    col_type: String,
    date_format: Option<String>,
}

struct BatchStats {
    rows_new: i64,
    rows_duplicate: i64,
    rows_invalid: i64,
}

pub(crate) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(crate) fn physical_name(id: &str) -> AppResult<String> {
    if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::new("bad_id", "รหัสตารางไม่ถูกต้อง"));
    }
    Ok(format!("t_{id}"))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn as_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

pub fn header_signature(headers: &[String]) -> String {
    let mut h = Sha256::new();
    for (i, name) in headers.iter().enumerate() {
        if i > 0 {
            h.update([0x1e]);
        }
        h.update(name.as_bytes());
    }
    hex::encode(h.finalize())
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

fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn blank(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|v| !v.is_empty())
}

fn normalize_kind(kind: &str) -> AppResult<&'static str> {
    match kind.trim() {
        "imported" => Ok("imported"),
        "reference" => Ok("reference"),
        "analysis" => Err(AppError::new(
            "invalid_kind",
            "ตาราง AI สร้างจากคำสั่งจัดหมวดในขั้นถัดไป",
        )),
        _ => Err(AppError::new("invalid_kind", "ชนิดตารางต้องเป็นข้อมูลหรืออ้างอิง")),
    }
}

fn normalize_type(kind: &str) -> AppResult<&'static str> {
    match kind.trim() {
        "text" => Ok("text"),
        "number" => Ok("number"),
        "date" => Ok("date"),
        "datetime" => Ok("datetime"),
        _ => Err(AppError::new("invalid_type", "ชนิดคอลัมน์ต้องเป็นข้อความ ตัวเลข วันที่ หรือวันเวลา")),
    }
}

fn normalize_card(kind: &str) -> AppResult<&'static str> {
    match kind.trim() {
        ONE_TO_ONE => Ok(ONE_TO_ONE),
        ONE_TO_MANY => Ok(ONE_TO_MANY),
        MANY_TO_ONE => Ok(MANY_TO_ONE),
        _ => Err(AppError::new(
            "bad_cardinality",
            "ความสัมพันธ์ต้องเป็น 1:1, 1:หลาย หรือ หลาย:1",
        )),
    }
}

fn looks_date(v: &str) -> bool {
    let v = v.trim();
    let parts: Vec<&str> = if v.contains('-') {
        v.split('-').collect()
    } else if v.contains('/') {
        v.split('/').collect()
    } else {
        return false;
    };
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    let nums: Vec<u32> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    if nums.len() != 3 {
        return false;
    }
    let year_first = parts[0].len() == 4;
    let year_last = parts[2].len() == 4;
    if !year_first && !year_last {
        return false;
    }
    let (y, m, d) = if year_first {
        (nums[0], nums[1], nums[2])
    } else {
        (nums[2], nums[1], nums[0])
    };
    (1900..=2700).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

fn looks_datetime(v: &str) -> bool {
    let v = v.trim();
    let (date, time) = if let Some(pair) = v.split_once(' ') {
        pair
    } else if let Some(pair) = v.split_once('T') {
        pair
    } else {
        return false;
    };
    looks_date(date)
        && time.len() >= 4
        && time.as_bytes().get(2) == Some(&b':')
        && time.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn looks_number(v: &str) -> bool {
    let raw = v.trim().replace([',', ' '], "");
    let t = raw.strip_suffix('%').unwrap_or(&raw);
    !t.is_empty() && t.chars().any(|c| c.is_ascii_digit()) && t.parse::<f64>().is_ok()
}

/// Guess `text | number | date | datetime` from cell text. Every non-empty sample must agree.
pub fn guess_column_type(values: &[String]) -> &'static str {
    let vals: Vec<&str> = values.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).take(80).collect();
    if vals.is_empty() {
        return "text";
    }
    if vals.iter().all(|v| looks_datetime(v)) {
        return "datetime";
    }
    if vals.iter().all(|v| looks_date(v)) {
        return "date";
    }
    if vals.iter().all(|v| looks_number(v)) {
        return "number";
    }
    "text"
}

fn profile(values: &[String]) -> (usize, usize, bool) {
    let vals: Vec<&str> = values.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    let set: HashSet<&str> = vals.iter().copied().collect();
    let unique = !vals.is_empty() && set.len() == vals.len();
    (vals.len(), set.len(), unique)
}

/// Share of non-empty `many` values that also appear in `one`.
fn coverage(many: &[String], one: &[String]) -> f64 {
    let one_set: HashSet<&str> = one.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    let many_vals: Vec<&str> = many.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if many_vals.is_empty() {
        return 0.0;
    }
    let hit = many_vals.iter().filter(|v| one_set.contains(*v)).count();
    hit as f64 / many_vals.len() as f64
}

/// Cardinality of `from` → `to`, plus match rate in `0.0..=1.0`.
///
/// The many side is the one measured. For 1:1 the longer side is measured.
/// When both sides repeat, the side with the higher distinct ratio is the "one" side.
/// A tie is `many_to_one`.
pub fn guess_link(from_vals: &[String], to_vals: &[String]) -> (&'static str, f64) {
    let (from_n, from_d, from_u) = profile(from_vals);
    let (to_n, to_d, to_u) = profile(to_vals);
    let card = if from_u && to_u {
        ONE_TO_ONE
    } else if from_u && !to_u {
        ONE_TO_MANY
    } else if !from_u && to_u {
        MANY_TO_ONE
    } else {
        let fr = if from_n == 0 { 0.0 } else { from_d as f64 / from_n as f64 };
        let tr = if to_n == 0 { 0.0 } else { to_d as f64 / to_n as f64 };
        if fr > tr {
            ONE_TO_MANY
        } else {
            MANY_TO_ONE
        }
    };
    let rate = match card {
        ONE_TO_MANY => coverage(to_vals, from_vals),
        ONE_TO_ONE => {
            if to_n >= from_n {
                coverage(to_vals, from_vals)
            } else {
                coverage(from_vals, to_vals)
            }
        }
        _ => coverage(from_vals, to_vals),
    };
    (card, rate)
}

fn assert_headers(headers: &[String]) -> AppResult<()> {
    if headers.len() < 2 {
        return Err(AppError::new("bad_header", "ต้องมีหัวคอลัมน์อย่างน้อย 2 คอลัมน์"));
    }
    let mut seen = HashSet::new();
    for h in headers {
        let t = h.trim();
        if t.is_empty() {
            return Err(AppError::new("bad_header", "หัวคอลัมน์ว่างไม่ได้"));
        }
        if t.chars().count() > 200 {
            return Err(AppError::new("bad_header", "ชื่อคอลัมน์ยาวเกิน 200 ตัวอักษร"));
        }
        if t.eq_ignore_ascii_case("_row") || t.eq_ignore_ascii_case("_import_id") {
            return Err(AppError::new("bad_header", "หัวคอลัมน์ใช้ชื่อ _row หรือ _import_id ไม่ได้"));
        }
        if !seen.insert(t.to_string()) {
            return Err(AppError::new("bad_header", "ชื่อคอลัมน์ซ้ำ"));
        }
    }
    Ok(())
}

fn name_taken(conn: &Connection, name: &str, except_id: &str) -> AppResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tables WHERE name = ?1 COLLATE NOCASE AND id <> ?2",
        params![name, except_id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn new_id(conn: &Connection) -> AppResult<String> {
    for _ in 0..8 {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM tables WHERE id = ?1", [&id], |r| r.get(0))?;
        if n == 0 {
            return Ok(id);
        }
    }
    Err(AppError::new("bad_id", "สร้างรหัสตารางไม่ได้"))
}

fn phys_exists(conn: &Connection, phys: &str) -> AppResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [phys],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn map_meta(r: &rusqlite::Row<'_>) -> rusqlite::Result<Meta> {
    Ok(Meta {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        key_column: r.get(3)?,
        header_signature: r.get(4)?,
        box_x: r.get::<_, Option<f64>>(5)?.unwrap_or(48.0),
        box_y: r.get::<_, Option<f64>>(6)?.unwrap_or(48.0),
        collapsed: r.get::<_, Option<i64>>(7)?.unwrap_or(0) != 0,
        sort: r.get::<_, Option<i64>>(8)?.unwrap_or(0),
    })
}

fn load_metas(conn: &Connection) -> AppResult<Vec<Meta>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, key_column, header_signature, box_x, box_y, collapsed, sort
         FROM tables ORDER BY COALESCE(sort, 0), name",
    )?;
    let rows = stmt.query_map([], map_meta)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn load_columns(conn: &Connection) -> AppResult<HashMap<String, Vec<ColumnDto>>> {
    let mut stmt = conn.prepare(
        "SELECT table_id, name, display_name, type, date_format, sort
         FROM columns ORDER BY table_id, sort, name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            ColumnDto {
                name: r.get(1)?,
                display_name: r.get(2)?,
                col_type: r.get(3)?,
                date_format: r.get(4)?,
                sort: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
            },
        ))
    })?;
    let mut map: HashMap<String, Vec<ColumnDto>> = HashMap::new();
    for row in rows {
        let (id, col) = row?;
        map.entry(id).or_default().push(col);
    }
    Ok(map)
}

fn count_rows(conn: &Connection, id: &str) -> AppResult<i64> {
    let phys = physical_name(id)?;
    if !phys_exists(conn, &phys)? {
        return Ok(0);
    }
    let sql = format!("SELECT COUNT(*) FROM {}", quote_ident(&phys));
    Ok(conn.query_row(&sql, [], |r| r.get(0))?)
}

fn to_dto(meta: Meta, columns: Vec<ColumnDto>, row_count: i64) -> DocTable {
    DocTable {
        id: meta.id,
        name: meta.name,
        kind: meta.kind,
        key_column: meta.key_column,
        header_signature: meta.header_signature,
        box_x: meta.box_x,
        box_y: meta.box_y,
        collapsed: meta.collapsed,
        sort: meta.sort,
        row_count,
        pending_rows: 0,
        columns,
    }
}

fn require_meta(conn: &Connection, id: &str) -> AppResult<Meta> {
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, key_column, header_signature, box_x, box_y, collapsed, sort
         FROM tables WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map([id], map_meta)?;
    rows.next().transpose()?.ok_or_else(|| AppError::new("not_found", "ไม่พบตาราง"))
}

fn require_dto(conn: &Connection, id: &str) -> AppResult<DocTable> {
    let meta = require_meta(conn, id)?;
    let cols = load_columns(conn)?.remove(&meta.id).unwrap_or_default();
    let n = count_rows(conn, &meta.id)?;
    Ok(to_dto(meta, cols, n))
}

pub fn list_tables(conn: &Connection) -> AppResult<Vec<DocTable>> {
    let metas = load_metas(conn)?;
    let mut cols = load_columns(conn)?;
    let mut out = Vec::with_capacity(metas.len());
    for meta in metas {
        let columns = cols.remove(&meta.id).unwrap_or_default();
        let row_count = count_rows(conn, &meta.id)?;
        out.push(to_dto(meta, columns, row_count));
    }
    Ok(out)
}

/// Resolve a table id or a unique name (case-insensitive).
pub fn find_table(conn: &Connection, id_or_name: &str) -> AppResult<DocTable> {
    let id_or_name = id_or_name.trim();
    if id_or_name.is_empty() {
        return Err(AppError::new("not_found", "ไม่พบตาราง"));
    }
    let tables = list_tables(conn)?;
    if let Some(t) = tables.iter().find(|t| t.id == id_or_name) {
        return Ok(t.clone());
    }
    let hits: Vec<&DocTable> = tables.iter().filter(|t| t.name.eq_ignore_ascii_case(id_or_name)).collect();
    match hits.as_slice() {
        [one] => return Ok((*one).clone()),
        [] => {}
        _ => return Err(AppError::new("ambiguous", "มีหลายตารางชื่อนี้")),
    }
    loose_table(&tables, id_or_name).cloned().ok_or_else(|| {
        let names = tables.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ");
        AppError::new("not_found", format!("ไม่พบตาราง \"{id_or_name}\" (มี: {names})"))
    })
}

/// Words people (and the chat model) use for "the ticket data" rather than a real table name.
const TICKET_WORDS: &[&str] = &["t_incidents", "ทิกเก็ต", "ตั๋ว", "ticket", "tickets", "incident", "incidents", "อินซิเดนต์", "ตารางทิกเก็ต", "ข้อมูลทิกเก็ต"];

/// Name lookups from chat: a unique partial match (either way, ignoring case and spaces), or a
/// generic "ticket" word → the imported (not reference / analysis) table with the most rows.
fn loose_table<'a>(tables: &'a [DocTable], wanted: &str) -> Option<&'a DocTable> {
    let squash = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    let w = squash(wanted);
    if w.is_empty() {
        return None;
    }
    let partial: Vec<&DocTable> = tables
        .iter()
        .filter(|t| {
            let n = squash(&t.name);
            !n.is_empty() && (n.contains(&w) || (w.chars().count() >= 3 && w.contains(&n)))
        })
        .collect();
    if let [one] = partial.as_slice() {
        return Some(one);
    }
    if TICKET_WORDS.iter().any(|k| squash(k) == w) {
        return tables.iter().filter(|t| t.kind == "imported").max_by_key(|t| t.row_count);
    }
    None
}

fn sample_rows(conn: &Connection, table: &DocTable) -> AppResult<Vec<Vec<String>>> {
    if table.columns.is_empty() {
        return Ok(Vec::new());
    }
    let phys = physical_name(&table.id)?;
    if !phys_exists(conn, &phys)? {
        return Ok(Vec::new());
    }
    let list = table.columns.iter().map(|c| quote_ident(&c.name)).collect::<Vec<_>>().join(", ");
    let sql = format!("SELECT {list} FROM {} ORDER BY _row LIMIT 5", quote_ident(&phys));
    let width = table.columns.len();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        let mut cells = Vec::with_capacity(width);
        for i in 0..width {
            cells.push(r.get::<_, Option<String>>(i)?.unwrap_or_default());
        }
        Ok(cells)
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn describe_table(conn: &Connection, id: &str) -> AppResult<TableDescription> {
    let table = require_dto(conn, id)?;
    let sample_rows = sample_rows(conn, &table)?;
    Ok(TableDescription { table, sample_rows })
}

fn column_of(parsed: &Parsed, index: usize) -> Vec<String> {
    parsed
        .rows
        .iter()
        .map(|(_, r)| r.get(index).cloned().unwrap_or_default())
        .collect()
}

fn distinct_samples(values: &[String], n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for v in values {
        let t = v.trim();
        if t.is_empty() || !seen.insert(t.to_string()) {
            continue;
        }
        out.push(t.to_string());
        if out.len() == n {
            break;
        }
    }
    out
}

fn stem_name(file_name: &str) -> String {
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ตาราง".into());
    let cleaned = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        "ตาราง".into()
    } else {
        truncate_chars(&cleaned, 80)
    }
}

fn unique_suggest(conn: &Connection, base: &str) -> AppResult<String> {
    let base = if base.is_empty() { "ตาราง".into() } else { truncate_chars(base, 80) };
    if !name_taken(conn, &base, "")? {
        return Ok(base);
    }
    for n in 2..100 {
        let suffix = format!(" ({n})");
        let room = 80usize.saturating_sub(suffix.chars().count());
        let candidate = format!("{}{suffix}", truncate_chars(&base, room));
        if !name_taken(conn, &candidate, "")? {
            return Ok(candidate);
        }
    }
    Err(AppError::new("name_taken", "มีตารางชื่อนี้อยู่แล้ว"))
}

pub fn preview_parsed(conn: &Connection, parsed: &Parsed) -> AppResult<TableFilePreview> {
    assert_headers(&parsed.headers)?;
    let mut columns = Vec::with_capacity(parsed.headers.len());
    for (i, name) in parsed.headers.iter().enumerate() {
        let values = column_of(parsed, i);
        columns.push(ColumnPreview {
            name: name.clone(),
            col_type: guess_column_type(&values).to_string(),
            samples: distinct_samples(&values, 5),
        });
    }
    let header_signature = header_signature(&parsed.headers);
    let matched_table_id = conn
        .query_row(
            "SELECT id FROM tables WHERE header_signature = ?1 ORDER BY COALESCE(sort, 0), name LIMIT 1",
            [&header_signature],
            |r| r.get(0),
        )
        .optional()?;
    Ok(TableFilePreview {
        suggested_name: unique_suggest(conn, &stem_name(&parsed.file_name))?,
        file_name: parsed.file_name.clone(),
        sheets: parsed.sheets.clone(),
        sheet: parsed.sheet.clone(),
        columns,
        header_signature,
        data_rows: as_i64(parsed.rows.len()),
        matched_table_id,
    })
}

fn column_plan(spec: &ImportTableSpec, parsed: &Parsed) -> AppResult<Vec<PlanCol>> {
    if spec.columns.is_empty() {
        return Ok(parsed
            .headers
            .iter()
            .enumerate()
            .map(|(i, h)| PlanCol {
                name: h.clone(),
                col_type: guess_column_type(&column_of(parsed, i)).to_string(),
                date_format: None,
            })
            .collect());
    }
    if spec.columns.len() != parsed.headers.len() {
        return Err(AppError::new("header_mismatch", "ชนิดคอลัมน์ไม่ครบตามไฟล์"));
    }
    let mut by_name: HashMap<String, (String, Option<String>)> = HashMap::new();
    for c in &spec.columns {
        let name = c.name.trim().to_string();
        if by_name.contains_key(&name) {
            return Err(AppError::new("bad_header", "ชื่อคอลัมน์ซ้ำ"));
        }
        let ty = normalize_type(&c.col_type)?.to_string();
        let fmt = c
            .date_format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, 40));
        by_name.insert(name, (ty, fmt));
    }
    let mut plan = Vec::with_capacity(parsed.headers.len());
    for h in &parsed.headers {
        let Some((ty, fmt)) = by_name.get(h) else {
            return Err(AppError::new("header_mismatch", "ชนิดคอลัมน์ไม่ตรงกับไฟล์"));
        };
        plan.push(PlanCol {
            name: h.clone(),
            col_type: ty.clone(),
            date_format: fmt.clone(),
        });
    }
    Ok(plan)
}

fn create_physical(conn: &Connection, id: &str, columns: &[String]) -> AppResult<()> {
    let phys = physical_name(id)?;
    let mut sql = format!("CREATE TABLE {} (_row INTEGER PRIMARY KEY, _import_id TEXT", quote_ident(&phys));
    for c in columns {
        sql.push_str(", ");
        sql.push_str(&quote_ident(c));
        sql.push_str(" TEXT");
    }
    sql.push(')');
    conn.execute(&sql, [])?;
    Ok(())
}

fn refresh_key_index(conn: &Connection, id: &str, key: Option<&str>) -> AppResult<()> {
    let phys = physical_name(id)?;
    let idx = format!("ix_{id}_key");
    conn.execute(&format!("DROP INDEX IF EXISTS {}", quote_ident(&idx)), [])?;
    if let Some(k) = key {
        conn.execute(
            &format!(
                "CREATE INDEX {} ON {} ({})",
                quote_ident(&idx),
                quote_ident(&phys),
                quote_ident(k)
            ),
            [],
        )?;
    }
    Ok(())
}

pub(crate) fn column_names(conn: &Connection, id: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM columns WHERE table_id = ?1 ORDER BY sort, name")?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn next_box(conn: &Connection) -> AppResult<(f64, f64, i64)> {
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM tables", [], |r| r.get(0))?;
    let sort: i64 = conn.query_row("SELECT COALESCE(MAX(sort), -1) + 1 FROM tables", [], |r| r.get(0))?;
    let col = n.rem_euclid(3);
    let row = n.div_euclid(3);
    Ok((48.0 + col as f64 * 300.0, 48.0 + row as f64 * 260.0, sort))
}

fn load_keys(conn: &Connection, id: &str, key: &str) -> AppResult<HashSet<String>> {
    let phys = physical_name(id)?;
    let sql = format!("SELECT {} FROM {}", quote_ident(key), quote_ident(&phys));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, Option<String>>(0))?;
    let mut set = HashSet::new();
    for row in rows {
        let v = row?.unwrap_or_default();
        let t = v.trim();
        if !t.is_empty() {
            set.insert(t.to_string());
        }
    }
    Ok(set)
}

fn next_row_id(conn: &Connection, id: &str) -> AppResult<i64> {
    let phys = physical_name(id)?;
    let sql = format!("SELECT COALESCE(MAX(_row), 0) FROM {}", quote_ident(&phys));
    let n: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
    Ok(n.saturating_add(1))
}

fn insert_batch(
    conn: &Connection,
    id: &str,
    import_id: &str,
    columns: &[String],
    headers: &[String],
    rows: &[(usize, Vec<String>)],
    key: Option<&str>,
) -> AppResult<BatchStats> {
    let key_at = match key {
        Some(k) => Some(
            columns
                .iter()
                .position(|c| c == k)
                .ok_or_else(|| AppError::new("bad_key", "ไม่พบคอลัมน์คีย์ในตาราง"))?,
        ),
        None => None,
    };
    let mut seen = match key {
        Some(k) => load_keys(conn, id, k)?,
        None => HashSet::new(),
    };
    let start = next_row_id(conn, id)?;
    let phys = physical_name(id)?;
    let mut sql = format!("INSERT INTO {} (_row, _import_id", quote_ident(&phys));
    for c in columns {
        sql.push_str(", ");
        sql.push_str(&quote_ident(c));
    }
    sql.push_str(") VALUES (?1, ?2");
    for i in 0..columns.len() {
        sql.push_str(&format!(", ?{}", i + 3));
    }
    sql.push(')');
    let index_of: Vec<Option<usize>> = columns.iter().map(|c| headers.iter().position(|h| h == c)).collect();
    let mut stmt = conn.prepare(&sql)?;
    let mut stats = BatchStats { rows_new: 0, rows_duplicate: 0, rows_invalid: 0 };
    let mut next = start;
    for (_, row) in rows {
        let cells: Vec<String> = index_of
            .iter()
            .map(|i| i.and_then(|i| row.get(i)).cloned().unwrap_or_default())
            .collect();
        if let Some(ki) = key_at {
            let k = cells.get(ki).map(|s| s.trim()).unwrap_or("");
            if k.is_empty() {
                stats.rows_invalid += 1;
                continue;
            }
            if !seen.insert(k.to_string()) {
                stats.rows_duplicate += 1;
                continue;
            }
        }
        let mut vals = Vec::with_capacity(cells.len() + 2);
        vals.push(rusqlite::types::Value::Integer(next));
        vals.push(rusqlite::types::Value::Text(import_id.to_string()));
        for c in &cells {
            vals.push(rusqlite::types::Value::Text(c.clone()));
        }
        stmt.execute(rusqlite::params_from_iter(vals.iter()))?;
        next = next.saturating_add(1);
        stats.rows_new += 1;
    }
    Ok(stats)
}

fn record_import(conn: &Connection, import_id: &str, table_id: &str, file_name: &str, stats: &BatchStats) -> AppResult<()> {
    conn.execute(
        "INSERT INTO imports(id, table_id, file_name, imported_at, rows_new, rows_duplicate, rows_invalid)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            import_id,
            table_id,
            truncate_chars(file_name, 240),
            now_ms().to_string(),
            stats.rows_new,
            stats.rows_duplicate,
            stats.rows_invalid
        ],
    )?;
    Ok(())
}

pub fn import_parsed(conn: &Connection, spec: &ImportTableSpec, parsed: &Parsed) -> AppResult<RowBatch> {
    assert_headers(&parsed.headers)?;
    let name = clean_name(&spec.name)?;
    let kind = normalize_kind(&spec.kind)?;
    if name_taken(conn, &name, "")? {
        return Err(AppError::new("name_taken", "มีตารางชื่อนี้อยู่แล้ว"));
    }
    let plan = column_plan(spec, parsed)?;
    let key = blank(spec.key_column.as_deref()).map(str::to_string);
    if let Some(k) = &key {
        if !plan.iter().any(|c| c.name == *k) {
            return Err(AppError::new("bad_key", "คอลัมน์คีย์ไม่อยู่ในไฟล์"));
        }
    }
    let id = new_id(conn)?;
    let sig = header_signature(&parsed.headers);
    let (x, y, sort) = next_box(conn)?;
    let names: Vec<String> = plan.iter().map(|c| c.name.clone()).collect();
    create_physical(conn, &id, &names)?;
    conn.execute(
        "INSERT INTO tables(id, name, kind, key_column, header_signature, box_x, box_y, collapsed, sort)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
        params![id, name, kind, key, sig, x, y, sort],
    )?;
    for (i, c) in plan.iter().enumerate() {
        conn.execute(
            "INSERT INTO columns(table_id, name, display_name, type, date_format, sort)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, c.name, c.name, c.col_type, c.date_format, as_i64(i)],
        )?;
    }
    let import_id = uuid::Uuid::new_v4().simple().to_string();
    let stats = insert_batch(conn, &id, &import_id, &names, &parsed.headers, &parsed.rows, key.as_deref())?;
    record_import(conn, &import_id, &id, &parsed.file_name, &stats)?;
    refresh_key_index(conn, &id, key.as_deref())?;
    let table = require_dto(conn, &id)?;
    Ok(RowBatch {
        table,
        rows_new: stats.rows_new,
        rows_duplicate: stats.rows_duplicate,
        rows_invalid: stats.rows_invalid,
    })
}

pub fn append_parsed(conn: &Connection, table_id: &str, parsed: &Parsed) -> AppResult<RowBatch> {
    assert_headers(&parsed.headers)?;
    let meta = require_meta(conn, table_id)?;
    if meta.kind == "analysis" {
        return Err(AppError::new(
            "not_data_table",
            "ตารางนี้เป็นผลจัดหมวด — เพิ่มข้อมูลที่ตารางต้นทาง",
        ));
    }
    let stored = column_names(conn, table_id)?;
    let sig = header_signature(&parsed.headers);
    let sig_ok = meta.header_signature.as_deref().map(|s| s == sig).unwrap_or(true);
    if stored != parsed.headers || !sig_ok {
        return Err(AppError::new(
            "header_mismatch",
            "หัวคอลัมน์ไม่ตรงกับตารางนี้ — ตรวจไฟล์เดือนใหม่",
        ));
    }
    let import_id = uuid::Uuid::new_v4().simple().to_string();
    let stats = insert_batch(
        conn,
        table_id,
        &import_id,
        &stored,
        &parsed.headers,
        &parsed.rows,
        meta.key_column.as_deref(),
    )?;
    record_import(conn, &import_id, table_id, &parsed.file_name, &stats)?;
    let table = require_dto(conn, table_id)?;
    Ok(RowBatch {
        table,
        rows_new: stats.rows_new,
        rows_duplicate: stats.rows_duplicate,
        rows_invalid: stats.rows_invalid,
    })
}

pub fn rename_table(conn: &Connection, id: &str, name: &str) -> AppResult<DocTable> {
    let name = clean_name(name)?;
    let meta = require_meta(conn, id)?;
    if meta.name != name {
        if name_taken(conn, &name, id)? {
            return Err(AppError::new("name_taken", "มีตารางชื่อนี้อยู่แล้ว"));
        }
        conn.execute("UPDATE tables SET name = ?1 WHERE id = ?2", params![name, id])?;
    }
    require_dto(conn, id)
}

pub fn delete_table(conn: &Connection, id: &str) -> AppResult<()> {
    let meta = require_meta(conn, id)?;
    let phys = physical_name(&meta.id)?;
    conn.execute(&format!("DROP TABLE IF EXISTS {}", quote_ident(&phys)), [])?;
    conn.execute("DELETE FROM relationships WHERE from_table = ?1 OR to_table = ?1", [&meta.id])?;
    conn.execute("DELETE FROM columns WHERE table_id = ?1", [&meta.id])?;
    conn.execute("DELETE FROM imports WHERE table_id = ?1", [&meta.id])?;
    conn.execute("DELETE FROM analyses WHERE table_id = ?1", [&meta.id])?;
    conn.execute("DELETE FROM tables WHERE id = ?1", [&meta.id])?;
    Ok(())
}

pub fn set_key_column(conn: &Connection, id: &str, column: Option<&str>) -> AppResult<DocTable> {
    let meta = require_meta(conn, id)?;
    let column = blank(column).map(str::to_string);
    if let Some(c) = &column {
        if !column_names(conn, id)?.iter().any(|n| n == c) {
            return Err(AppError::new("no_column", "ไม่พบคอลัมน์นี้ในตาราง"));
        }
    }
    conn.execute("UPDATE tables SET key_column = ?1 WHERE id = ?2", params![column, meta.id])?;
    refresh_key_index(conn, id, column.as_deref())?;
    require_dto(conn, id)
}

pub fn set_table_box(conn: &Connection, id: &str, x: f64, y: f64, collapsed: bool) -> AppResult<DocTable> {
    if !x.is_finite() || !y.is_finite() || !(-1.0e6..1.0e6).contains(&x) || !(-1.0e6..1.0e6).contains(&y) {
        return Err(AppError::new("bad_box", "ตำแหน่งกล่องไม่ถูกต้อง"));
    }
    let meta = require_meta(conn, id)?;
    conn.execute(
        "UPDATE tables SET box_x = ?1, box_y = ?2, collapsed = ?3 WHERE id = ?4",
        params![x, y, i64::from(collapsed), meta.id],
    )?;
    require_dto(conn, id)
}

fn column_values(conn: &Connection, table_id: &str, col: &str) -> AppResult<Vec<String>> {
    if !column_names(conn, table_id)?.iter().any(|n| n == col) {
        return Err(AppError::new("no_column", "ไม่พบคอลัมน์นี้ในตาราง"));
    }
    let phys = physical_name(table_id)?;
    let sql = format!("SELECT {} FROM {}", quote_ident(col), quote_ident(&phys));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, Option<String>>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?.unwrap_or_default());
    }
    Ok(out)
}

fn map_rel(r: &rusqlite::Row<'_>) -> rusqlite::Result<RelationshipDto> {
    Ok(RelationshipDto {
        id: r.get(0)?,
        from_table: r.get(1)?,
        from_col: r.get(2)?,
        to_table: r.get(3)?,
        to_col: r.get(4)?,
        cardinality: r.get(5)?,
        match_rate: r.get(6)?,
        active: r.get::<_, Option<i64>>(7)?.unwrap_or(1) != 0,
    })
}

const REL_SQL: &str = "SELECT id, from_table, from_col, to_table, to_col, cardinality, match_rate, active FROM relationships";

pub fn list_relationships(conn: &Connection) -> AppResult<Vec<RelationshipDto>> {
    let mut stmt = conn.prepare(&format!("{REL_SQL} ORDER BY from_table, to_table"))?;
    let rows = stmt.query_map([], map_rel)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn require_rel(conn: &Connection, id: &str) -> AppResult<RelationshipDto> {
    let mut stmt = conn.prepare(&format!("{REL_SQL} WHERE id = ?1"))?;
    let mut rows = stmt.query_map([id], map_rel)?;
    rows.next().transpose()?.ok_or_else(|| AppError::new("not_found", "ไม่พบเส้นเชื่อม"))
}

fn pair_exists(conn: &Connection, from_table: &str, from_col: &str, to_table: &str, to_col: &str) -> AppResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM relationships
         WHERE (from_table = ?1 AND from_col = ?2 AND to_table = ?3 AND to_col = ?4)
            OR (from_table = ?3 AND from_col = ?4 AND to_table = ?1 AND to_col = ?2)",
        params![from_table, from_col, to_table, to_col],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

pub fn create_relationship(
    conn: &Connection,
    from_table: &str,
    from_col: &str,
    to_table: &str,
    to_col: &str,
) -> AppResult<RelationshipDto> {
    if from_table == to_table {
        return Err(AppError::new("same_table", "ลากไปคอลัมน์ของอีกตาราง"));
    }
    let _ = require_meta(conn, from_table)?;
    let _ = require_meta(conn, to_table)?;
    let from_vals = column_values(conn, from_table, from_col)?;
    let to_vals = column_values(conn, to_table, to_col)?;
    if pair_exists(conn, from_table, from_col, to_table, to_col)? {
        return Err(AppError::new("rel_exists", "มีเส้นเชื่อมคู่นี้อยู่แล้ว"));
    }
    let (card, rate) = guess_link(&from_vals, &to_vals);
    let id = uuid::Uuid::new_v4().simple().to_string();
    conn.execute(
        "INSERT INTO relationships(id, from_table, from_col, to_table, to_col, cardinality, match_rate, active)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
        params![id, from_table, from_col, to_table, to_col, card, rate],
    )?;
    require_rel(conn, &id)
}

pub fn update_relationship(
    conn: &Connection,
    id: &str,
    cardinality: Option<&str>,
    active: Option<bool>,
) -> AppResult<RelationshipDto> {
    if cardinality.is_none() && active.is_none() {
        return Err(AppError::new("empty_patch", "ไม่มีอะไรให้แก้"));
    }
    let _ = require_rel(conn, id)?;
    if let Some(c) = cardinality {
        let card = normalize_card(c)?;
        conn.execute("UPDATE relationships SET cardinality = ?1 WHERE id = ?2", params![card, id])?;
    }
    if let Some(a) = active {
        conn.execute(
            "UPDATE relationships SET active = ?1 WHERE id = ?2",
            params![i64::from(a), id],
        )?;
    }
    require_rel(conn, id)
}

pub fn delete_relationship(conn: &Connection, id: &str) -> AppResult<()> {
    let n = conn.execute("DELETE FROM relationships WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(AppError::new("not_found", "ไม่พบเส้นเชื่อม"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::schema;

    fn conn() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.incask");
        schema::create_empty_file(&p, "test").unwrap();
        let c = Connection::open(&p).unwrap();
        (dir, c)
    }

    fn parsed(name: &str, headers: &[&str], rows: &[&[&str]]) -> Parsed {
        Parsed {
            file_name: name.into(),
            sheets: vec!["CSV".into()],
            sheet: "CSV".into(),
            headers: headers.iter().map(|s| (*s).to_string()).collect(),
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, r)| (i + 2, r.iter().map(|c| (*c).to_string()).collect()))
                .collect(),
        }
    }

    fn spec(name: &str, kind: &str, key: Option<&str>, headers: &[&str]) -> ImportTableSpec {
        ImportTableSpec {
            path: format!("{name}.csv"),
            sheet: None,
            name: name.into(),
            kind: kind.into(),
            key_column: key.map(str::to_string),
            columns: headers
                .iter()
                .map(|h| ImportColumn {
                    name: (*h).to_string(),
                    col_type: "text".into(),
                    date_format: None,
                })
                .collect(),
        }
    }

    #[test]
    fn guesses_column_types() {
        assert_eq!(guess_column_type(&["1".into(), "2".into(), "3.5".into()]), "number");
        assert_eq!(guess_column_type(&["2026-10-01".into(), "2026-10-02".into()]), "date");
        assert_eq!(guess_column_type(&["2026-10-01 10:00:00".into()]), "datetime");
        assert_eq!(guess_column_type(&["INC1".into(), "2".into()]), "text");
    }

    #[test]
    fn guesses_cardinality_and_match_rate() {
        let (card, rate) = guess_link(&["a".into(), "b".into()], &["b".into(), "a".into()]);
        assert_eq!(card, ONE_TO_ONE);
        assert!((rate - 1.0).abs() < 1e-9);

        let from = vec!["a".into(), "b".into()];
        let to = vec!["a".into(), "a".into(), "b".into(), "b".into(), "z".into()];
        let (card, rate) = guess_link(&from, &to);
        assert_eq!(card, ONE_TO_MANY);
        assert!((rate - 0.8).abs() < 1e-9);

        let mut many: Vec<String> = (0..24).map(|i| format!("k{i}")).collect();
        many.push("k0".into());
        many.push("missing".into());
        let one: Vec<String> = (0..24).map(|i| format!("k{i}")).collect();
        let (card, rate) = guess_link(&many, &one);
        assert_eq!(card, MANY_TO_ONE);
        assert!((rate - 25.0 / 26.0).abs() < 1e-9);

        let left = vec!["a".into(), "a".into(), "b".into(), "c".into()];
        let right = vec!["a".into(), "a".into(), "a".into(), "b".into()];
        let (card, _) = guess_link(&left, &right);
        assert_eq!(card, ONE_TO_MANY);
    }

    #[test]
    fn import_creates_physical_table_and_dedupes_on_append() {
        let (_dir, c) = conn();
        let headers = ["เลข", "เรื่อง"];
        let first = parsed("oct.csv", &headers, &[&["A", "หนึ่ง"], &["A", "ซ้ำ"], &["", "ว่าง"], &["B", "สอง"]]);
        let batch = import_parsed(&c, &spec("ทิกเก็ต", "imported", Some("เลข"), &headers), &first).unwrap();
        assert_eq!(batch.rows_new, 2);
        assert_eq!(batch.rows_duplicate, 1);
        assert_eq!(batch.rows_invalid, 1);
        assert_eq!(batch.table.row_count, 2);
        assert_eq!(batch.table.key_column.as_deref(), Some("เลข"));
        assert_eq!(batch.table.kind, "imported");

        let phys = physical_name(&batch.table.id).unwrap();
        let phys_info = quote_ident(&phys);
        let pk_sql = format!("SELECT pk FROM pragma_table_info({phys_info}) WHERE name = '_row'");
        let pk: i64 = c.query_row(&pk_sql, [], |r| r.get(0)).unwrap();
        assert_eq!(pk, 1);
        let import_sql = format!("SELECT COUNT(*) FROM pragma_table_info({phys_info}) WHERE name = '_import_id'");
        let import_col: i64 = c.query_row(&import_sql, [], |r| r.get(0)).unwrap();
        assert_eq!(import_col, 1);

        let second = parsed("nov.csv", &headers, &[&["B", "ซ้ำเดิม"], &["C", "ใหม่"], &["", "ว่าง"], &["C", "ซ้ำในไฟล์"]]);
        let again = append_parsed(&c, &batch.table.id, &second).unwrap();
        assert_eq!(again.rows_new, 1);
        assert_eq!(again.rows_duplicate, 2);
        assert_eq!(again.rows_invalid, 1);
        assert_eq!(again.table.row_count, 3);

        let bad = parsed("bad.csv", &["เลข", "อื่น"], &[&["D", "x"]]);
        let err = append_parsed(&c, &batch.table.id, &bad).unwrap_err();
        assert_eq!(err.code, "header_mismatch");
        assert_eq!(require_dto(&c, &batch.table.id).unwrap().row_count, 3);

        let described = describe_table(&c, &batch.table.id).unwrap();
        assert_eq!(described.sample_rows.len(), 3);
        assert_eq!(described.sample_rows[0][0], "A");
    }

    #[test]
    fn relationship_match_rate_and_delete_drops_physical_table() {
        let (_dir, c) = conn();
        let dim = parsed("svc.csv", &["รหัส", "ชื่อ"], &[&["S1", "Internet"], &["S2", "IPTV"]]);
        let fact = parsed(
            "tix.csv",
            &["เลข", "เซอร์วิส"],
            &[&["1", "Internet"], &["2", "Internet"], &["3", "IPTV"], &["4", "IPTV"], &["5", "อื่น"]],
        );
        let services = import_parsed(&c, &spec("เซอร์วิส", "reference", Some("รหัส"), &["รหัส", "ชื่อ"]), &dim).unwrap();
        let tickets = import_parsed(&c, &spec("ทิกเก็ต", "imported", Some("เลข"), &["เลข", "เซอร์วิส"]), &fact).unwrap();
        let rel = create_relationship(&c, &services.table.id, "ชื่อ", &tickets.table.id, "เซอร์วิส").unwrap();
        assert_eq!(rel.cardinality, ONE_TO_MANY);
        let rate = rel.match_rate.unwrap();
        assert!((rate - 0.8).abs() < 1e-9, "{rate}");
        assert!(rel.active);

        let updated = update_relationship(&c, &rel.id, Some(MANY_TO_ONE), Some(false)).unwrap();
        assert_eq!(updated.cardinality, MANY_TO_ONE);
        assert!(!updated.active);

        let dup = create_relationship(&c, &tickets.table.id, "เซอร์วิส", &services.table.id, "ชื่อ").unwrap_err();
        assert_eq!(dup.code, "rel_exists");

        delete_table(&c, &tickets.table.id).unwrap();
        assert!(list_tables(&c).unwrap().iter().all(|t| t.id != tickets.table.id));
        assert!(list_relationships(&c).unwrap().is_empty());
        let left: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [physical_name(&tickets.table.id).unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        assert_eq!(list_tables(&c).unwrap().len(), 1);
    }
}
