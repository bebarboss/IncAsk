//! Convert a v0.6 project SQLite file into a v2 `.incask` (SPEC_v2 §1, step 10).
//! Tickets become an imported table, taxonomy a reference table, classifications an analysis table.

use super::{analysis, model, report, schema};
use crate::errors::{AppError, AppResult};
use crate::ingest::Parsed;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyImportResult {
    pub path: String,
    pub imported_rows: i64,
    pub reference_rows: i64,
    pub analysis_rows: i64,
}

pub fn convert(src: &Path, dest: &Path, app_version: &str) -> AppResult<LegacyImportResult> {
    if dest.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("incask")) != Some(true) {
        return Err(AppError::new("bad_path", "ปลายทางต้องเป็นไฟล์ .incask"));
    }
    if dest.exists() {
        return Err(AppError::new("file_exists", "มีไฟล์นี้อยู่แล้ว"));
    }
    let mut legacy = Connection::open(src)?;
    if schema::get_meta(&legacy, "format")?.as_deref() == Some(schema::FORMAT_V2) {
        return Err(AppError::new("already_v2", "ไฟล์นี้เป็น IncAsk v2 อยู่แล้ว"));
    }
    crate::db::migrate::migrate(&mut legacy).map_err(|e| AppError::new("db", format!("อัปเกรดโปรเจกต์เก่าไม่ได้: {e}")))?;
    let has_tickets: bool = legacy
        .query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'tickets'", [], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !has_tickets {
        return Err(AppError::new("bad_file", "ไม่ใช่โปรเจกต์ IncAsk แบบเก่า"));
    }

    schema::create_empty_file(dest, app_version)?;
    let dest_conn = Connection::open(dest)?;
    let (imported_rows, ticket_id, ticket_rows) = import_tickets(&legacy, &dest_conn)?;
    let (reference_rows, tax_id, levels) = import_taxonomy(&legacy, &dest_conn)?;
    let analysis_rows = import_analysis(&legacy, &dest_conn, &ticket_id, tax_id.as_deref(), &levels, &ticket_rows)?;
    if let (Some(tax), true) = (tax_id.as_deref(), column_exists_v2(&dest_conn, &ticket_id, "เซอร์วิส")?) {
        let _ = model::create_relationship(&dest_conn, &ticket_id, "เซอร์วิส", tax, "เซอร์วิส");
    }
    let _ = report::create_page(&dest_conn, "หน้า 1");
    Ok(LegacyImportResult {
        path: dest.to_string_lossy().into_owned(),
        imported_rows,
        reference_rows,
        analysis_rows,
    })
}

fn column_exists_v2(conn: &Connection, table_id: &str, name: &str) -> AppResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM columns WHERE table_id = ?1 AND name = ?2",
        rusqlite::params![table_id, name],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

struct TicketPos {
    src_row: i64,
    ticket_no: String,
}

fn import_tickets(legacy: &Connection, dest: &Connection) -> AppResult<(i64, String, Vec<TicketPos>)> {
    let mut extra_keys = BTreeSet::new();
    let mut stmt = legacy.prepare("SELECT source_json FROM tickets")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for row in rows {
        if let Ok(v) = serde_json::from_str::<Value>(&row?) {
            if let Some(obj) = v.as_object() {
                for k in obj.keys() {
                    if !matches!(k.as_str(), "เลขทิกเก็ต" | "วันที่" | "เดือน" | "เซอร์วิส" | "ข้อความปัญหา") {
                        extra_keys.insert(k.clone());
                    }
                }
            }
        }
    }
    let mut headers = vec!["เลขทิกเก็ต".into(), "วันที่".into(), "เดือน".into(), "เซอร์วิส".into(), "ข้อความปัญหา".into()];
    headers.extend(extra_keys.iter().cloned());
    let mut data = Vec::new();
    let mut stmt = legacy.prepare("SELECT ticket_no, date, month, service, problem_text, source_json FROM tickets ORDER BY date, ticket_no")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
    })?;
    for row in rows {
        let (no, date, month, service, problem, source_json) = row?;
        let extra: BTreeMap<String, Value> = serde_json::from_str(&source_json).unwrap_or_default();
        let mut cells = vec![no, date, month, service, problem];
        for k in &extra_keys {
            cells.push(extra.get(k).and_then(|v| v.as_str().map(|s| s.to_string()).or_else(|| Some(v.to_string()))).unwrap_or_default());
        }
        data.push(cells);
    }
    let parsed = parsed("legacy-tickets", &headers, &data);
    let spec = spec("ทิกเก็ต", "imported", Some("เลขทิกเก็ต"), &headers, |name| {
        if name == "วันที่" { "date" } else if name == "เดือน" { "text" } else { "text" }
    });
    let batch = model::import_parsed(dest, &spec, &parsed)?;
    let phys = model::quote_ident(&model::physical_name(&batch.table.id)?);
    let mut stmt = dest.prepare(&format!("SELECT _row, \"เลขทิกเก็ต\" FROM {phys}"))?;
    let positions = stmt
        .query_map([], |r| Ok(TicketPos { src_row: r.get(0)?, ticket_no: r.get(1)? }))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((batch.rows_new, batch.table.id, positions))
}

fn import_taxonomy(legacy: &Connection, dest: &Connection) -> AppResult<(i64, Option<String>, Vec<String>)> {
    let services: Vec<(String, Vec<String>)> = {
        let mut stmt = legacy.prepare("SELECT name, columns_json FROM services ORDER BY sort, name")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (name, cols) = row?;
            let cols: Vec<String> = serde_json::from_str(&cols).unwrap_or_default();
            out.push((name, cols));
        }
        out
    };
    if services.is_empty() {
        return Ok((0, None, Vec::new()));
    }
    let mut levels = Vec::new();
    for (_, cols) in &services {
        for c in cols {
            if !levels.contains(c) {
                levels.push(c.clone());
            }
        }
    }
    let mut headers = vec!["เซอร์วิส".into()];
    headers.extend(levels.iter().cloned());
    headers.push("คำอธิบาย".into());
    headers.push("ตัวอย่าง".into());
    headers.push("ต้นเหตุ".into());
    let mut data = Vec::new();
    let mut stmt = legacy.prepare(
        "SELECT s.name, r.values_json, r.description, r.examples, r.cause
         FROM taxonomy_rows r JOIN services s ON s.id = r.service_id
         ORDER BY s.sort, r.sort",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?))
    })?;
    for row in rows {
        let (service, values_json, description, examples, cause) = row?;
        let values: BTreeMap<String, String> = serde_json::from_str(&values_json).unwrap_or_default();
        let mut cells = vec![service];
        for level in &levels {
            cells.push(values.get(level).cloned().unwrap_or_default());
        }
        cells.push(description.unwrap_or_default());
        cells.push(examples.unwrap_or_default());
        cells.push(cause.unwrap_or_default());
        data.push(cells);
    }
    let parsed = parsed("legacy-taxonomy", &headers, &data);
    let spec = spec("หมวดหมู่", "reference", None, &headers, |_| "text");
    let batch = model::import_parsed(dest, &spec, &parsed)?;
    Ok((batch.rows_new, Some(batch.table.id), levels))
}

fn import_analysis(
    legacy: &Connection,
    dest: &Connection,
    ticket_id: &str,
    tax_id: Option<&str>,
    levels: &[String],
    tickets: &[TicketPos],
) -> AppResult<i64> {
    let instruction = legacy_instruction(legacy)?;
    let mut output = levels.to_vec();
    let mut classified = Vec::new();
    let mut stmt = legacy.prepare(
        "SELECT t.ticket_no, c.fields_json, c.ai_fields_json, c.confidence, c.reason, c.source
         FROM tickets t JOIN classifications c ON c.ticket_id = t.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<f64>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    for row in rows {
        let (no, fields, ai, confidence, reason, source) = row?;
        let map: BTreeMap<String, String> = fields.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        for k in map.keys() {
            if !output.contains(k) && !matches!(k.as_str(), "เลขทิกเก็ต" | "วันที่" | "เดือน" | "เซอร์วิส" | "ข้อความปัญหา") {
                output.push(k.clone());
            }
        }
        classified.push((no, map, ai, confidence, reason, source));
    }
    if output.is_empty() {
        output.push("หมวด".into());
    }
    let mut def = json!({
        "source_table": ticket_id,
        "text_columns": ["ข้อความปัญหา"],
        "output_columns": output,
        "carry_columns": ["เลขทิกเก็ต", "วันที่", "เดือน", "เซอร์วิส"],
        "instruction": instruction,
        "low_confidence": 0.7
    });
    if let Some(tax) = tax_id {
        def["taxonomy"] = json!({
            "table": tax,
            "group_by_source": "เซอร์วิส",
            "group_by_taxonomy": "เซอร์วิส",
            "levels": levels,
            "description": "คำอธิบาย",
            "examples": "ตัวอย่าง"
        });
    }
    let id = analysis::create_analysis(dest, &def, Some(&instruction), Some("ผลจัดหมวด"))?;
    let mut seeds = Vec::new();
    for (no, map, ai, confidence, reason, source) in classified {
        let Some(pos) = tickets.iter().find(|t| t.ticket_no == no) else { continue };
        let mut values = BTreeMap::new();
        if let Some(ticket_cells) = ticket_cells(dest, ticket_id, pos.src_row)? {
            for (k, v) in ticket_cells {
                if matches!(k.as_str(), "เลขทิกเก็ต" | "วันที่" | "เดือน" | "เซอร์วิส") {
                    values.insert(k, v);
                }
            }
        }
        for (k, v) in map {
            values.insert(k, v);
        }
        seeds.push(analysis::SeedRow {
            src_row: pos.src_row,
            values,
            confidence,
            reason: reason.unwrap_or_default(),
            source: map_source(&source).into(),
            ai_fields_json: ai,
        });
    }
    let n = analysis::seed_rows(dest, &id, &seeds)?;
    Ok(n as i64)
}

fn ticket_cells(dest: &Connection, table_id: &str, src_row: i64) -> AppResult<Option<BTreeMap<String, String>>> {
    let names = model::column_names(dest, table_id)?;
    if names.is_empty() {
        return Ok(None);
    }
    let phys = model::quote_ident(&model::physical_name(table_id)?);
    let list = names.iter().map(|n| model::quote_ident(n)).collect::<Vec<_>>().join(", ");
    let sql = format!("SELECT {list} FROM {phys} WHERE _row = ?1");
    let mut stmt = dest.prepare(&sql)?;
    let mut rows = stmt.query([src_row])?;
    let Some(row) = rows.next()? else { return Ok(None) };
    let mut map = BTreeMap::new();
    for (i, name) in names.iter().enumerate() {
        map.insert(name.clone(), row.get::<_, Option<String>>(i)?.unwrap_or_default());
    }
    Ok(Some(map))
}

fn legacy_instruction(legacy: &Connection) -> AppResult<String> {
    let raw = crate::db::get_pref(legacy, "cause_config")?;
    let text = raw
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("instructions").and_then(|x| x.as_str()).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty());
    Ok(text.unwrap_or_else(|| "จัดหมวดตามตารางหมวดหมู่".into()))
}

fn map_source(source: &str) -> &str {
    match source {
        "human" | "ai" | "cache" | "error" => source,
        "unknown_service" => "error",
        _ => "ai",
    }
}

fn parsed(name: &str, headers: &[String], rows: &[Vec<String>]) -> Parsed {
    Parsed {
        file_name: format!("{name}.csv"),
        sheets: vec!["legacy".into()],
        sheet: "legacy".into(),
        headers: headers.to_vec(),
        rows: rows.iter().enumerate().map(|(i, r)| (i + 2, r.clone())).collect(),
    }
}

fn spec(name: &str, kind: &str, key: Option<&str>, headers: &[String], ty: impl Fn(&str) -> &'static str) -> model::ImportTableSpec {
    model::ImportTableSpec {
        path: format!("{name}.csv"),
        sheet: None,
        name: name.into(),
        kind: kind.into(),
        key_column: key.map(|s| s.to_string()),
        columns: headers
            .iter()
            .map(|h| model::ImportColumn { name: h.clone(), col_type: ty(h).into(), date_format: None })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_project_tickets_taxonomy_and_keeps_human_rows() {
        let dir = tempfile::tempdir().unwrap();
        let (src, conn) = crate::export::testdata::project(dir.path(), "เก่า");
        drop(conn);
        let dest = dir.path().join("เก่า.incask");
        let result = convert(&src, &dest, "test").unwrap();
        assert_eq!(result.imported_rows, 3);
        assert!(result.reference_rows >= 1);
        assert_eq!(result.analysis_rows, 2);
        let c = Connection::open(&dest).unwrap();
        let analysis_id: String = c.query_row("SELECT table_id FROM analyses", [], |r| r.get(0)).unwrap();
        let phys = model::quote_ident(&model::physical_name(&analysis_id).unwrap());
        let human: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {phys} WHERE _source = 'human'"), [], |r| r.get(0)).unwrap();
        assert_eq!(human, 1);
        let flags_table = model::find_table(&c, &analysis_id).unwrap();
        let flags = analysis::flags(&c, &flags_table).unwrap();
        assert_eq!(flags.pending_rows, 1);
    }
}
