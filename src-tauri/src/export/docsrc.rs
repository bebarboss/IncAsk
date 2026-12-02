//! v2 export: read analysis tables instead of the v0.6 tickets table.
//! CSV and HTML keep the ticket-shaped payload. Excel is one flat sheet per analysis table
//! because the day/week workbook needs the old taxonomy layout.

use super::{html, Scope};
use crate::document::{analysis, model, schema};
use crate::errors::{AppError, AppResult};
use crate::results::Row;
use crate::taxonomy::Service;
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::path::Path;

pub fn is_v2(conn: &Connection) -> bool {
    matches!(schema::get_meta(conn, "format"), Ok(Some(v)) if v == schema::FORMAT_V2)
}

fn bundle(conn: &Connection, scope: &Scope) -> AppResult<(Vec<Row>, Vec<String>, Vec<Service>)> {
    let rows = analysis::rows_as_tickets(conn, &scope.from, &scope.to, scope.service.as_deref())?;
    if rows.is_empty() && model::list_tables(conn)?.iter().all(|t| t.kind != "analysis") {
        return Err(AppError::new("no_analysis", "ยังไม่มีตาราง Analysis ให้ส่งออก"));
    }
    let mut cats = Vec::new();
    for row in &rows {
        for k in row.fields.keys() {
            if !cats.contains(k) {
                cats.push(k.clone());
            }
        }
    }
    let mut names = BTreeSet::new();
    for row in &rows {
        names.insert(if row.service.is_empty() { "ทั่วไป".to_string() } else { row.service.clone() });
    }
    if names.is_empty() {
        names.insert("ทั่วไป".into());
    }
    let palette = ["#217346", "#2F6FB0", "#C47B2B", "#7B4FB0"];
    let services = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| Service {
            id: format!("svc{i}"),
            name,
            color: palette[i % palette.len()].into(),
            columns: cats.clone(),
            taxonomy_version: 1,
            sort: i as i64,
        })
        .collect();
    Ok((rows, cats, services))
}

pub fn export_csv(conn: &Connection, scope: &Scope, path: &Path) -> AppResult<usize> {
    let (rows, cats, _) = bundle(conn, scope)?;
    let mut src_headers = Vec::new();
    for row in &rows {
        for k in row.source_row.keys() {
            if !src_headers.contains(k) {
                src_headers.push(k.clone());
            }
        }
    }
    let mut buf = vec![0xEF, 0xBB, 0xBF];
    {
        let mut w = csv::WriterBuilder::new().from_writer(&mut buf);
        let err = |e: csv::Error| AppError::new("io", format!("เขียน CSV ไม่ได้: {e}"));
        let mut head = vec!["เลขทิกเก็ต".into(), "วันที่".into(), "เดือน".into(), "เซอร์วิส".into(), "ข้อความปัญหา".into()];
        head.extend(src_headers.iter().cloned());
        head.extend(cats.iter().cloned());
        head.extend(["ความมั่นใจ".into(), "ที่มา".into()]);
        w.write_record(&head).map_err(err)?;
        for r in &rows {
            let mut rec = vec![r.ticket_no.clone(), r.date.clone(), r.month.clone(), r.service.clone(), r.problem_text.clone()];
            for h in &src_headers {
                rec.push(r.source_row.get(h).and_then(|v| v.as_str()).unwrap_or("").to_string());
            }
            for c in &cats {
                rec.push(r.fields.get(c).cloned().unwrap_or_default());
            }
            rec.push(r.confidence.map(|c| format!("{c:.2}")).unwrap_or_default());
            rec.push(r.source.clone());
            w.write_record(&rec).map_err(err)?;
        }
        w.flush()?;
    }
    std::fs::write(path, buf)?;
    Ok(rows.len())
}

pub fn export_html(conn: &Connection, scope: &Scope, project: (&str, &str), template: &str, out: &Path) -> AppResult<usize> {
    let (rows, cats, services) = bundle(conn, scope)?;
    let mut src_headers = Vec::new();
    for row in &rows {
        for k in row.source_row.keys() {
            if !src_headers.contains(k) {
                src_headers.push(k.clone());
            }
        }
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Svc<'a> {
        name: &'a str,
        color: &'a str,
        columns: &'a [String],
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Payload<'a> {
        v: u32,
        project: (&'a str, &'a str),
        exported_at: String,
        from: &'a str,
        to: &'a str,
        services: Vec<Svc<'a>>,
        categories: &'a [String],
        source_headers: &'a [String],
        views: Vec<serde_json::Value>,
        #[allow(clippy::type_complexity)]
        tickets: Vec<(String, String, String, String, String, Vec<String>, Option<f64>, String, Option<Vec<String>>, Option<String>, Vec<String>, Option<String>)>,
    }
    let payload = Payload {
        v: 1,
        project,
        exported_at: chrono_now(),
        from: &scope.from,
        to: &scope.to,
        services: services.iter().map(|s| Svc { name: &s.name, color: &s.color, columns: &s.columns }).collect(),
        categories: &cats,
        source_headers: &src_headers,
        views: Vec::new(),
        tickets: rows
            .iter()
            .map(|r| {
                let catv = cats.iter().map(|c| r.fields.get(c).cloned().unwrap_or_default()).collect();
                let ai = r.ai_fields.as_ref().map(|a| cats.iter().map(|c| a.get(c).cloned().unwrap_or_default()).collect());
                let src = src_headers.iter().map(|h| r.source_row.get(h).and_then(|v| v.as_str()).unwrap_or("").to_string()).collect();
                (r.ticket_no.clone(), r.date.clone(), r.month.clone(), r.service.clone(), r.problem_text.clone(), catv, r.confidence, r.source.clone(), ai, r.edited_by.clone(), src, r.cause.clone())
            })
            .collect(),
    };
    let json = serde_json::to_string(&payload)?;
    let html = html::render(template, &json)?;
    std::fs::write(out, html.as_bytes())?;
    Ok(html.len())
}

fn chrono_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}")
}

pub fn export_xlsx(conn: &Connection, scope: &Scope, path: &Path) -> AppResult<usize> {
    let (rows, cats, _) = bundle(conn, scope)?;
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let _ = ws.set_name("Analysis");
    let mut head = vec!["เลขทิกเก็ต".to_string(), "วันที่".to_string(), "เดือน".to_string(), "เซอร์วิส".to_string(), "ข้อความปัญหา".to_string()];
    head.extend(cats.iter().cloned());
    head.push("ความมั่นใจ".into());
    head.push("ที่มา".into());
    for (c, h) in head.iter().enumerate() {
        ws.write_string(0, c as u16, h).map_err(|e| AppError::new("export", format!("เขียน Excel ไม่ได้: {e}")))?;
    }
    for (i, r) in rows.iter().enumerate() {
        let row = (i + 1) as u32;
        let mut cells = vec![r.ticket_no.clone(), r.date.clone(), r.month.clone(), r.service.clone(), r.problem_text.clone()];
        for c in &cats {
            cells.push(r.fields.get(c).cloned().unwrap_or_default());
        }
        cells.push(r.confidence.map(|c| format!("{c:.2}")).unwrap_or_default());
        cells.push(r.source.clone());
        for (c, value) in cells.iter().enumerate() {
            ws.write_string(row, c as u16, value).map_err(|e| AppError::new("export", format!("เขียน Excel ไม่ได้: {e}")))?;
        }
    }
    wb.save(path).map_err(|e| AppError::new("export", format!("เขียน Excel ไม่ได้: {e}")))?;
    Ok(rows.len())
}
