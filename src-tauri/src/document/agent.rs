//! Model and report chat tools (SPEC_v2 §4.3, §6.1, §9).
//! Tool definitions are JSON. `execute_tool` is the only way a tool runs.
//! Costly tools (create / update / run analysis, summarize) return a confirm card
//! until `confirmed` is set. With a Gateway key, `chat_turn_llm` uses tool calling;
//! without a key (or on failure) it falls back to the keyword planner.

use super::{analysis, model, report, tables};
use crate::errors::{AppError, AppResult};
use crate::llm::{self, ChatMessage};
use crate::redact::redact;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

const COSTLY: &[&str] = &["create_analysis", "update_analysis", "run_analysis", "summarize_category"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatToolCall {
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatConfirmCard {
    pub id: String,
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimate_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimate_cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnPart {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<ChatToolCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ChatConfirmCard>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocChatResult {
    pub parts: Vec<ChatTurnPart>,
    pub tokens_in: i64,
    pub tokens_out: i64,
}

#[derive(Debug)]
pub enum ToolOutput {
    Done(Value),
    Confirm(ChatConfirmCard),
}

pub fn is_costly(name: &str) -> bool {
    COSTLY.contains(&name)
}

pub fn tool_definitions(scope: &str) -> AppResult<Value> {
    let tools: &[(&str, &str, Value)] = match scope {
        "model" => &[
            ("list_tables", "รายชื่อตารางในไฟล์", obj()),
            ("describe_table", "ชื่อคอลัมน์ ชนิด และตัวอย่างไม่เกิน 5 แถว", props(&[("table", "string")])),
            ("create_relationship", "สร้างเส้นเชื่อมระหว่างสองคอลัมน์", props(&[("fromTable", "string"), ("fromCol", "string"), ("toTable", "string"), ("toCol", "string")])),
            ("update_relationship", "แก้ cardinality หรือปิดเส้นเชื่อม", props(&[("id", "string"), ("cardinality", "string"), ("active", "boolean")])),
            ("create_analysis", "สร้างตาราง Analysis — carry_columns คัดลอกคีย์/บริบทจากต้นทาง และ output_columns เป็นคอลัมน์ผล AI", props(&[("def", "object"), ("name", "string"), ("instruction", "string")])),
            ("update_analysis", "แก้ def หรือคำสั่งของตาราง Analysis", props(&[("table", "string"), ("def", "object"), ("instruction", "string")])),
            ("run_analysis", "จัดหมวดเฉพาะแถวที่ยังไม่มีผล", props(&[("table", "string"), ("newRowsOnly", "boolean")])),
            ("add_ai_column", "เพิ่มคอลัมน์ที่ AI ตัดสินให้ทุกแถวในตาราง Analysis เช่น name=ต้นเหตุ instruction=ตอบ user หรือ โปรแกรม แล้วต้องรันจัดใหม่ทุกแถว (run_analysis newRowsOnly=false) เพื่อเติมค่า", props(&[("table", "string"), ("name", "string"), ("instruction", "string")])),
            ("rename_table", "เปลี่ยนชื่อตาราง", props(&[("table", "string"), ("name", "string")])),
            ("set_key_column", "ตั้งคอลัมน์คีย์ ใช้กันแถวซ้ำตอนเพิ่มข้อมูล", props(&[("table", "string"), ("column", "string")])),
        ],
        "report" => &[
            ("create_page", "เพิ่มหน้ารายงาน", props(&[("name", "string")])),
            ("create_visual", "วางวิชวลบนหน้า", props(&[("type", "string"), ("page", "string"), ("title", "string"), ("fields", "object"), ("x", "number"), ("y", "number"), ("w", "number"), ("h", "number")])),
            ("update_visual_fields", "แก้ฟิลด์ของวิชวล", props(&[("id", "string"), ("fields", "object")])),
            ("update_visual_format", "แก้รูปแบบของวิชวล", props(&[("id", "string"), ("format", "object")])),
            ("move_resize_visual", "ย้ายหรือปรับขนาดวิชวล", props(&[("id", "string"), ("x", "number"), ("y", "number"), ("w", "number"), ("h", "number")])),
            ("arrange_page", "จัดหลายวิชวลในหน้า", props(&[("page", "string"), ("items", "array")])),
            ("delete_visual", "ลบวิชวล", props(&[("id", "string")])),
            ("summarize_category", "สรุปจำนวนต่อค่าในคอลัมน์ ต้องยืนยันก่อน", props(&[("table", "string"), ("column", "string")])),
        ],
        _ => return Err(AppError::new("bad_scope", "ขอบเขตแชทต้องเป็น model หรือ report")),
    };
    Ok(Value::Array(tools.iter().map(|(name, desc, params)| {
        json!({
            "type": "function",
            "function": { "name": name, "description": desc, "parameters": params }
        })
    }).collect()))
}

fn obj() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn props(fields: &[(&str, &str)]) -> Value {
    let mut properties = serde_json::Map::new();
    for (name, ty) in fields {
        properties.insert((*name).into(), json!({"type": ty}));
    }
    json!({"type": "object", "properties": properties, "additionalProperties": false})
}

fn arg<'a>(v: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    v.get(camel).or_else(|| v.get(snake))
}

fn arg_str<'a>(v: &'a Value, camel: &str, snake: &str) -> &'a str {
    arg(v, camel, snake).and_then(|x| x.as_str()).unwrap_or("").trim()
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn execute_tool(conn: &Connection, scope: &str, name: &str, args: &Value, confirmed: bool) -> AppResult<ToolOutput> {
    let defs = tool_definitions(scope)?;
    let known = defs.as_array().is_some_and(|arr| {
        arr.iter().any(|t| t.pointer("/function/name").and_then(|v| v.as_str()) == Some(name))
    });
    if !known {
        return Err(AppError::new("unknown_tool", format!("ไม่มีคำสั่ง {name} ในหน้านี้")));
    }
    if is_costly(name) && !confirmed {
        return Ok(ToolOutput::Confirm(confirm_card(conn, name, args)?));
    }
    let value = match name {
        "list_tables" => {
            let tables = tables::list_doc_tables(conn)?;
            json!(tables.iter().map(|t| json!({
                "id": t.id, "name": t.name, "kind": t.kind, "rowCount": t.row_count,
                "columns": t.columns.iter().map(|c| json!({"name": c.name, "kind": c.kind, "key": c.key})).collect::<Vec<_>>()
            })).collect::<Vec<_>>())
        }
        "describe_table" => {
            let id = arg_str(args, "table", "table_id");
            let d = tables::describe_doc_table(conn, id)?;
            let samples: Vec<Value> = d.sample_rows.iter().take(5).map(|row| {
                let mut m = serde_json::Map::new();
                for (k, v) in row {
                    let text = v.as_str().unwrap_or("");
                    m.insert(k.clone(), json!(redact(&clip(text, 80))));
                }
                Value::Object(m)
            }).collect();
            json!({"id": d.table.id, "name": d.table.name, "rowCount": d.table.row_count, "columns": d.table.columns, "sampleRows": samples})
        }
        "create_relationship" => {
            let (from, from_col, to, to_col) = tables::resolve_pair(
                conn,
                arg_str(args, "fromTable", "from_table"),
                arg_str(args, "fromCol", "from_col"),
                arg_str(args, "toTable", "to_table"),
                arg_str(args, "toCol", "to_col"),
            )?;
            let rel = tables::create_relationship(conn, &tables::RelationshipInput {
                from_table: from,
                from_col,
                to_table: to,
                to_col,
                cardinality: arg(args, "cardinality", "cardinality").and_then(|v| v.as_str()).map(|s| s.to_string()),
                active: arg(args, "active", "active").and_then(|v| v.as_bool()),
            })?;
            serde_json::to_value(rel)?
        }
        "update_relationship" => {
            let rel = tables::update_relationship(conn, arg_str(args, "id", "id"), &tables::RelationshipPatch {
                cardinality: arg(args, "cardinality", "cardinality").and_then(|v| v.as_str()).map(|s| s.to_string()),
                active: arg(args, "active", "active").and_then(|v| v.as_bool()),
            })?;
            serde_json::to_value(rel)?
        }
        "create_analysis" => {
            let def = analysis::fill_defaults(conn, &arg(args, "def", "def_json").cloned().unwrap_or_else(|| args.clone()))?;
            let id = analysis::create_analysis(
                conn,
                &def,
                arg(args, "instruction", "instruction").and_then(|v| v.as_str()),
                arg(args, "name", "name").and_then(|v| v.as_str()),
            )?;
            // created on the user's confirmation, which also covered classifying its rows: the
            // screen starts the run (Gateway, progress) right away
            json!({"tableId": id, "startRun": {"table": id, "newRowsOnly": true}, "message": "สร้างตาราง Analysis แล้ว กำลังเริ่มจัดหมวด"})
        }
        "update_analysis" => {
            let id = arg_str(args, "table", "table_id");
            let def = arg(args, "def", "def_json").cloned().unwrap_or(json!({}));
            analysis::update_analysis(conn, id, &def, arg(args, "instruction", "instruction").and_then(|v| v.as_str()))?;
            json!({"tableId": id, "updated": true})
        }
        "run_analysis" => {
            let id = arg_str(args, "table", "table_id");
            let new_only = arg(args, "newRowsOnly", "new_rows_only").and_then(|v| v.as_bool()).unwrap_or(true);
            // The run itself calls the Gateway and must not hold the document lock, so the chat
            // hands it to the screen, which starts the `run_analysis` command (with progress).
            let table = if id.trim().is_empty() { "t_incidents" } else { id };
            json!({"startRun": {"table": table, "newRowsOnly": new_only}, "message": "เริ่มจัดหมวดแล้ว ดูความคืบหน้าที่แถบด้านล่าง"})
        }
        "add_ai_column" => {
            let id = arg_str(args, "table", "table_id");
            let id = if id.is_empty() {
                model::list_tables(conn)?.into_iter().find(|t| t.kind == "analysis").map(|t| t.id).unwrap_or_default()
            } else {
                id.to_string()
            };
            analysis::add_ai_column(conn, &id, arg_str(args, "name", "name"), arg_str(args, "instruction", "instruction"))?;
            json!({"tableId": id, "column": arg_str(args, "name", "name"), "message": "เพิ่มคอลัมน์แล้ว — รันจัดใหม่ทุกแถวเพื่อเติมค่า"})
        }
        "rename_table" => {
            let table = tables::rename_doc_table(conn, arg_str(args, "table", "table_id"), arg_str(args, "name", "name"))?;
            json!({"id": table.id, "name": table.name})
        }
        "set_key_column" => {
            let column = arg(args, "column", "column").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
            let table = tables::set_doc_key_column(conn, arg_str(args, "table", "table_id"), column)?;
            json!({"id": table.id, "key": column})
        }
        "create_page" => serde_json::to_value(report::create_page(conn, arg_str(args, "name", "name"))?)?,
        "create_visual" => {
            let page = page_of(conn, arg_str(args, "page", "page_id"))?;
            let ty = arg_str(args, "type", "type");
            let ty = if ty.is_empty() { "pivot" } else { ty };
            let n = report::list_visuals(conn, &page)?.len() as f64;
            let vis = report::create_visual(conn, &report::ReportVisualInput {
                page_id: page,
                visual_type: ty.into(),
                title: Some(arg_str(args, "title", "title").to_string()).filter(|s| !s.is_empty()),
                x: arg(args, "x", "x").and_then(|v| v.as_f64()).unwrap_or(48.0 + n * 24.0),
                y: arg(args, "y", "y").and_then(|v| v.as_f64()).unwrap_or(48.0 + n * 16.0),
                w: arg(args, "w", "w").and_then(|v| v.as_f64()).unwrap_or(520.0),
                h: arg(args, "h", "h").and_then(|v| v.as_f64()).unwrap_or(320.0),
                fields_json: arg(args, "fields", "fields_json").cloned(),
                format_json: arg(args, "format", "format_json").cloned(),
            })?;
            serde_json::to_value(vis)?
        }
        "update_visual_fields" => {
            let fields = arg(args, "fields", "fields_json").cloned().unwrap_or(json!({}));
            serde_json::to_value(report::update_visual_fields(conn, arg_str(args, "id", "id"), &fields)?)?
        }
        "update_visual_format" => {
            let format = arg(args, "format", "format_json").cloned().unwrap_or(json!({}));
            serde_json::to_value(report::update_visual_format(conn, arg_str(args, "id", "id"), &format)?)?
        }
        "move_resize_visual" => serde_json::to_value(report::move_resize_visual(
            conn,
            arg_str(args, "id", "id"),
            arg(args, "x", "x").and_then(|v| v.as_f64()).unwrap_or(48.0),
            arg(args, "y", "y").and_then(|v| v.as_f64()).unwrap_or(48.0),
            arg(args, "w", "w").and_then(|v| v.as_f64()).unwrap_or(480.0),
            arg(args, "h", "h").and_then(|v| v.as_f64()).unwrap_or(320.0),
        )?)?,
        "arrange_page" => {
            let page = page_of(conn, arg_str(args, "page", "page_id"))?;
            let items = arg(args, "items", "items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            serde_json::to_value(report::arrange_page(conn, &page, &items)?)?
        }
        "delete_visual" => {
            report::delete_visual(conn, arg_str(args, "id", "id"))?;
            json!({"deleted": true})
        }
        "summarize_category" => {
            let table = arg_str(args, "table", "table_id");
            let column = arg_str(args, "column", "column");
            let counts = report::top_counts(conn, table, column, 8)?;
            json!({
                "column": column,
                "counts": counts.iter().map(|(k, n)| json!({"value": k, "n": n})).collect::<Vec<_>>(),
                "note": "สรุปจากจำนวนในไฟล์ ไม่ได้ส่งข้อความทิกเก็ตไป Gateway"
            })
        }
        _ => return Err(AppError::new("unknown_tool", format!("ไม่มีคำสั่ง {name}"))),
    };
    Ok(ToolOutput::Done(value))
}

fn page_of(conn: &Connection, id_or_name: &str) -> AppResult<String> {
    let pages = report::list_pages(conn)?;
    if id_or_name.is_empty() {
        if let Some(p) = pages.first() {
            return Ok(p.id.clone());
        }
        return Ok(report::create_page(conn, "")?.id);
    }
    if let Some(p) = pages.iter().find(|p| p.id == id_or_name || p.name.eq_ignore_ascii_case(id_or_name)) {
        return Ok(p.id.clone());
    }
    Err(AppError::new("not_found", "ไม่พบหน้ารายงาน"))
}

pub fn confirm_card(conn: &Connection, name: &str, args: &Value) -> AppResult<ChatConfirmCard> {
    let table = arg_str(args, "table", "table_id");
    // create_analysis: check the definition now, so a wrong table/column is answered before the
    // user is asked to confirm (and the chat model can correct it)
    let source = if name == "create_analysis" {
        let def = arg(args, "def", "def_json").cloned().unwrap_or_else(|| args.clone());
        Some(analysis::check_def(conn, &analysis::fill_defaults(conn, &def)?)?)
    } else {
        None
    };
    let rows = match &source {
        Some(t) => t.row_count,
        None => analysis::estimate_rows(conn, if table.is_empty() { "t_incidents" } else { table }).unwrap_or(0),
    };
    let tokens = rows.saturating_mul(400).max(1);
    let (title, detail, id) = match name {
        "create_analysis" => (
            "สร้างตาราง Analysis".to_string(),
            format!(
                "จะสร้างตารางผลจัดหมวดจากตาราง \"{}\" แล้วจัดหมวดด้วย AI ประมาณ {rows} แถว (ส่งข้อความทิกเก็ตไป Gateway)",
                source.as_ref().map(|t| t.name.as_str()).unwrap_or("")
            ),
            "create-analysis".to_string(),
        ),
        "update_analysis" => (
            "แก้ตาราง Analysis".to_string(),
            "จะบันทึกคำจำกัดความใหม่ และเพิ่มเลขรุ่นหมวดหมู่ แถวที่คนแก้ไว้ไม่ถูกลบ".to_string(),
            "update-analysis".to_string(),
        ),
        "run_analysis" => {
            let new_only = arg(args, "newRowsOnly", "new_rows_only").and_then(|v| v.as_bool()).unwrap_or(true);
            (
                "รันวิเคราะห์หมวดหมู่".to_string(),
                if new_only {
                    format!("จะจัดเฉพาะแถวที่ยังไม่มีผล ประมาณ {rows} แถว ไม่แตะแถวที่คนแก้")
                } else {
                    format!("จะจัดใหม่ทุกแถวที่ไม่ได้ถูกคนแก้ ประมาณ {rows} แถว")
                },
                if new_only { format!("run-new:{table}") } else { format!("run-all:{table}") },
            )
        }
        _ => (
            "สรุปหมวดจากข้อมูลในไฟล์".to_string(),
            format!("จะนับค่าที่พบบ่อยประมาณ {rows} แถว โดยไม่ส่งข้อความทิกเก็ตออกไป"),
            "summarize".to_string(),
        ),
    };
    Ok(ChatConfirmCard { id, title, detail, estimate_tokens: Some(tokens), estimate_cost: None })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn insert_msg(conn: &Connection, scope: &str, role: &str, content: &str, actions: Option<&str>) -> AppResult<()> {
    conn.execute(
        "INSERT INTO chat_messages(id, scope, role, content, actions_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![uuid::Uuid::new_v4().simple().to_string(), scope, role, clip(&redact(content), 8000), actions, now_ms().to_string()],
    )?;
    Ok(())
}

fn last_pending(conn: &Connection, scope: &str) -> AppResult<Option<Value>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT actions_json FROM chat_messages WHERE scope = ?1 AND role = 'assistant' AND actions_json IS NOT NULL ORDER BY created_at DESC LIMIT 1",
            [scope],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(None) };
    let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    Ok(v.get("pending").cloned())
}

fn is_yes(message: &str) -> bool {
    matches!(message.trim(), "ยืนยัน" | "ยืนยันและเริ่ม" | "ตกลง" | "เริ่ม" | "ok" | "confirm")
}

fn apply_planned(conn: &Connection, scope: &str, planned: Vec<Planned>) -> AppResult<(Vec<ChatTurnPart>, Option<Value>)> {
    let mut parts = Vec::new();
    let mut pending = None;
    for step in planned {
        match step {
            Planned::Say(text) => parts.push(ChatTurnPart { kind: "text".into(), text: Some(text), tool: None, confirm: None }),
            Planned::Run(spec) => {
                let name = spec.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = spec.get("args").cloned().unwrap_or(json!({}));
                let confirmed = spec.get("confirmed").and_then(|v| v.as_bool()).unwrap_or(false);
                let out = match execute_tool(conn, scope, name, &args, confirmed) {
                    Ok(out) => out,
                    Err(e) => {
                        parts.push(ChatTurnPart { kind: "text".into(), text: Some(format!("ทำไม่สำเร็จ: {}", e.message)), tool: None, confirm: None });
                        continue;
                    }
                };
                match out {
                    ToolOutput::Confirm(card) => {
                        pending = Some(json!({"name": name, "args": args, "confirmed": true}));
                        parts.push(ChatTurnPart { kind: "text".into(), text: Some(card.detail.clone()), tool: None, confirm: None });
                        parts.push(ChatTurnPart { kind: "confirm".into(), text: None, tool: None, confirm: Some(card) });
                    }
                    ToolOutput::Done(value) => {
                        let text = outcome_text(name, &value);
                        parts.push(ChatTurnPart {
                            kind: "tool".into(),
                            text: None,
                            tool: Some(ChatToolCall { name: name.into(), args: compact(&value) }),
                            confirm: None,
                        });
                        parts.push(ChatTurnPart { kind: "text".into(), text: Some(text), tool: None, confirm: None });
                    }
                }
            }
        }
    }
    if parts.is_empty() {
        parts.push(ChatTurnPart { kind: "text".into(), text: Some("ยังทำรายการนั้นจากแชทไม่ได้".into()), tool: None, confirm: None });
    }
    Ok((parts, pending))
}

fn finish_turn(conn: &Connection, scope: &str, message: &str, parts: Vec<ChatTurnPart>, pending: Option<Value>, tokens_in: i64, tokens_out: i64) -> AppResult<DocChatResult> {
    let actions = json!({"pending": pending, "tools": parts.iter().filter_map(|p| p.tool.as_ref().map(|t| t.name.clone())).collect::<Vec<_>>()});
    let text = parts.iter().filter_map(|p| p.text.clone()).collect::<Vec<_>>().join("\n");
    insert_msg(conn, scope, "assistant", &text, Some(&actions.to_string()))?;
    Ok(DocChatResult {
        parts,
        tokens_in: if tokens_in > 0 { tokens_in } else { (message.chars().count() as i64 + 3) / 4 },
        tokens_out: if tokens_out > 0 { tokens_out } else { (text.chars().count() as i64 + 3) / 4 },
    })
}

/// Keyword planner (offline / no key). Prefer `chat_turn_llm` when a Gateway key is available.
pub fn chat_turn(conn: &Connection, scope: &str, message: &str, model_name: &str) -> AppResult<DocChatResult> {
    let _ = model_name;
    if scope != "model" && scope != "report" {
        return Err(AppError::new("bad_scope", "ขอบเขตแชทต้องเป็น model หรือ report"));
    }
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::new("empty", "พิมพ์คำสั่งก่อน"));
    }
    insert_msg(conn, scope, "user", message, None)?;
    let planned = if is_yes(message) {
        match last_pending(conn, scope)? {
            Some(p) => vec![Planned::Run(p)],
            None => vec![Planned::Say("ยังไม่มีงานที่รอการยืนยัน".into())],
        }
    } else {
        plan(conn, scope, message)?
    };
    let (parts, pending) = apply_planned(conn, scope, planned)?;
    finish_turn(conn, scope, message, parts, pending, 0, 0)
}

fn schema_brief(conn: &Connection, scope: &str) -> AppResult<String> {
    let mut lines = Vec::new();
    for t in model::list_tables(conn)? {
        let cols: Vec<_> = t.columns.iter().map(|c| c.name.as_str()).take(120).collect();
        lines.push(format!("{} [{}] id={} cols={}", t.name, t.kind, t.id, cols.join(",")));
    }
    if scope == "report" {
        for p in report::list_pages(conn)? {
            let vis = report::list_visuals(conn, &p.id)?;
            lines.push(format!("page {} id={} visuals={}", p.name, p.id, vis.len()));
            for v in vis {
                // ids + current fields so the model can change an existing visual
                lines.push(format!("  visual id={} type={} title={} fields={}", v.id, v.visual_type, v.title, clip(&v.fields_json.to_string(), 600)));
            }
        }
    }
    Ok(lines.join("\n"))
}

/// Gateway tool-calling turn. Falls back to the keyword planner when the call fails.
pub async fn chat_turn_llm(
    conn: &Connection,
    scope: &str,
    message: &str,
    model_name: &str,
    chat_url: &str,
    api_key: &str,
) -> AppResult<DocChatResult> {
    if scope != "model" && scope != "report" {
        return Err(AppError::new("bad_scope", "ขอบเขตแชทต้องเป็น model หรือ report"));
    }
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::new("empty", "พิมพ์คำสั่งก่อน"));
    }
    insert_msg(conn, scope, "user", message, None)?;

    if is_yes(message) {
        let planned = match last_pending(conn, scope)? {
            Some(p) => vec![Planned::Run(p)],
            None => vec![Planned::Say("ยังไม่มีงานที่รอการยืนยัน".into())],
        };
        let (parts, pending) = apply_planned(conn, scope, planned)?;
        return finish_turn(conn, scope, message, parts, pending, 0, 0);
    }

    let tools = tool_definitions(scope)?;
    let brief = schema_brief(conn, scope).unwrap_or_default();
    let system = if scope == "model" {
        format!(
            "คุณเป็นผู้ช่วยออกแบบโมเดลข้อมูลใน IncAsk ตอบเป็นภาษาไทยสั้นๆ \
ใช้เฉพาะ tool ที่ให้มา ห้ามสร้างคำสั่งนอกรายการ อ้างตารางด้วย id จากรายการด้านล่างเสมอ \
ถ้า tool ตอบ error ให้แก้ argument แล้วเรียกใหม่ \
สร้าง Analysis: def = {{\"source_table\": id ตารางทิกเก็ต, \"text_columns\": [คอลัมน์ข้อความปัญหา], \"carry_columns\": [คีย์/วันที่/กลุ่ม], \
\"taxonomy\": {{\"table\": id ตารางหมวดหมู่, \"levels\": [คอลัมน์หมวดตามลำดับชั้น]}}}} \
เห็นแค่ schema ด้านล่าง (ไม่ใช่ข้อมูลเต็ม):\n{brief}"
        )
    } else {
        format!(
            "คุณเป็นผู้ช่วยจัดหน้ารายงานใน IncAsk ตอบเป็นภาษาไทยสั้นๆ \
ใช้เฉพาะ tool ที่ให้มา ห้ามสร้างคำสั่งนอกรายการ อ้างวิชวลด้วย id \
fields ของวิชวล: {{\"table\": id ตารางหลัก, pivot ใช้ \"rows\"/\"cols\"/\"values\"/\"filters\" (รายการชื่อคอลัมน์), \
กราฟแท่ง/เส้นใช้ \"x\", \"y\", \"legend\", donut ใช้ \"legend\", \"values\", card ใช้ \"measure\"; \
values ใส่ \"count\" = นับแถว หรือ \"sum:คอลัมน์\" / \"avg:คอลัมน์\"; \
คอลัมน์จากตารางอื่นใส่ \"meta\": {{\"rows:ชื่อคอลัมน์\": {{\"tableId\": id}}}}}} \
แยกวันที่: ต่อท้ายชื่อคอลัมน์ด้วย @year @quarter @month @week @day \
เช่นแยก ปี เดือน วัน = \"rows\": [\"CreateDate@year\", \"CreateDate@month\", \"CreateDate@day\"] \
(อ่านวันที่แบบ 25/11/2026 ได้) แก้วิชวลเดิมใช้ update_visual_fields โดยส่ง fields ครบทุกช่อง schema:\n{brief}"
        )
    };

    let mut messages = vec![ChatMessage::new("system", system), ChatMessage::new("user", message)];
    let mut parts = Vec::new();
    let mut pending = None;
    let mut tokens_in: i64 = 0;
    let mut tokens_out: i64 = 0;
    let mut last_err: Option<String> = None;

    for _round in 0..4 {
        let completion = match llm::complete(&llm::Request {
            url: chat_url,
            key: api_key,
            model: model_name,
            messages: &messages,
            max_tokens: Some(2048),
            json_mode: false,
            timeout: Duration::from_secs(90),
            tools: Some(&tools),
            tool_choice: Some("auto"),
        })
        .await
        {
            Ok(c) => c,
            Err(_) => {
                // Drop the user row we just inserted? Keep it — planner continues after the same user msg.
                // Re-plan without inserting user again: undo by planning on existing message.
                let planned = plan(conn, scope, message)?;
                let (p, pend) = apply_planned(conn, scope, planned)?;
                return finish_turn(conn, scope, message, p, pend, 0, 0);
            }
        };
        tokens_in += completion.prompt_tokens as i64;
        tokens_out += completion.completion_tokens as i64;

        if completion.tool_calls.is_empty() {
            let text = completion.content.trim();
            if !text.is_empty() {
                parts.push(ChatTurnPart { kind: "text".into(), text: Some(clip(&redact(text), 4000)), tool: None, confirm: None });
            }
            break;
        }

        messages.push(ChatMessage {
            role: "assistant".into(),
            content: if completion.content.is_empty() { None } else { Some(completion.content.clone()) },
            tool_calls: completion.raw_tool_calls.clone(),
            tool_call_id: None,
            name: None,
        });

        for tc in &completion.tool_calls {
            let args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
            let confirmed = !is_costly(&tc.name);
            // A tool error goes back to the model as the tool result so it can correct itself
            // (wrong table name, missing column …) instead of ending the whole turn.
            let out = match execute_tool(conn, scope, &tc.name, &args, confirmed) {
                Ok(out) => out,
                Err(e) => {
                    last_err = Some(e.message.clone());
                    messages.push(ChatMessage::tool_result(&tc.id, &tc.name, json!({"error": e.message}).to_string()));
                    continue;
                }
            };
            match out {
                ToolOutput::Confirm(card) => {
                    pending = Some(json!({"name": tc.name, "args": args, "confirmed": true}));
                    parts.push(ChatTurnPart { kind: "text".into(), text: Some(card.detail.clone()), tool: None, confirm: None });
                    parts.push(ChatTurnPart { kind: "confirm".into(), text: None, tool: None, confirm: Some(card) });
                    messages.push(ChatMessage::tool_result(&tc.id, &tc.name, "needs_user_confirm"));
                }
                ToolOutput::Done(value) => {
                    let text = outcome_text(&tc.name, &value);
                    parts.push(ChatTurnPart {
                        kind: "tool".into(),
                        text: None,
                        tool: Some(ChatToolCall { name: tc.name.clone(), args: compact(&value) }),
                        confirm: None,
                    });
                    parts.push(ChatTurnPart { kind: "text".into(), text: Some(text.clone()), tool: None, confirm: None });
                    // list_tables as one line per table (the JSON with every column was cut off
                    // and left the model with nothing usable)
                    let payload = if tc.name == "list_tables" {
                        schema_brief(conn, scope).unwrap_or_else(|_| value.to_string())
                    } else {
                        redact(&value.to_string())
                    };
                    messages.push(ChatMessage::tool_result(&tc.id, &tc.name, clip(&payload, 8000)));
                }
            }
            if pending.is_some() {
                break;
            }
        }
        if pending.is_some() {
            break;
        }
    }

    if parts.is_empty() {
        if let Some(e) = last_err {
            // the model gave up after a tool error: say what failed rather than guessing
            parts.push(ChatTurnPart { kind: "text".into(), text: Some(format!("ทำไม่สำเร็จ: {e}")), tool: None, confirm: None });
            return finish_turn(conn, scope, message, parts, pending, tokens_in, tokens_out);
        }
        let planned = plan(conn, scope, message)?;
        let (p, pend) = apply_planned(conn, scope, planned)?;
        return finish_turn(conn, scope, message, p, pend, tokens_in, tokens_out);
    }
    finish_turn(conn, scope, message, parts, pending, tokens_in, tokens_out)
}

enum Planned {
    Say(String),
    Run(Value),
}

fn plan(conn: &Connection, scope: &str, message: &str) -> AppResult<Vec<Planned>> {
    let low = message.to_lowercase();
    if scope == "model" {
        if low.contains("เชื่อม") || low.contains("relationship") || low.contains("join") {
            return plan_link(conn);
        }
        if low.contains("จัดหมวด") || low.contains("analysis") || low.contains("วิเคราะห์") {
            return Ok(vec![
                Planned::Say("งานนี้ใช้โทเคนหรือเขียนผลจำนวนมาก ต้องยืนยันก่อน".into()),
                Planned::Run(json!({"name": "run_analysis", "args": {"table": "t_incidents", "newRowsOnly": true}, "confirmed": false})),
            ]);
        }
        if low.contains("เปลี่ยนชื่อ") || low.contains("rename") {
            return plan_rename(conn, message);
        }
        if low.contains("คีย์") || low.contains("key column") {
            return plan_key(conn, message);
        }
        return Ok(vec![Planned::Run(json!({"name": "list_tables", "args": {}, "confirmed": true}))]);
    }
    if low.contains("สรุปอาการ") || low.contains("วิเคราะห์หมวด") || low.contains("สรุปหมวด") {
        let table = model::list_tables(conn)?.into_iter().find(|t| t.kind == "analysis").map(|t| t.id).unwrap_or_default();
        let column = model::find_table(conn, &table).ok().and_then(|t| t.columns.first().map(|c| c.name.clone())).unwrap_or_default();
        return Ok(vec![Planned::Run(json!({"name": "summarize_category", "args": {"table": table, "column": column}, "confirmed": false}))]);
    }
    if low.contains("หน้าใหม่") || low.contains("สร้างหน้า") {
        return Ok(vec![Planned::Run(json!({"name": "create_page", "args": {"name": clip(message, 40)}, "confirmed": true}))]);
    }
    if low.contains("ลบ") && (low.contains("วิชวล") || low.contains("กราฟ") || low.contains("pivot")) {
        return plan_delete_visual(conn);
    }
    let ty = if low.contains("โดนัท") || low.contains("donut") {
        "donut"
    } else if low.contains("เส้น") || low.contains("line") {
        "line"
    } else if low.contains("การ์ด") || low.contains("card") {
        "card"
    } else if low.contains("slicer") || low.contains("สไลเซอร์") {
        "slicer"
    } else if low.contains("แท่งซ้อน") || low.contains("stacked") {
        "stacked_bar"
    } else if low.contains("แท่ง") || low.contains("bar") {
        "bar"
    } else if low.contains("pivot") || low.contains("สรุป") || low.contains("ตารางไขว้") || low.contains("ไขว้") {
        "pivot"
    } else {
        ""
    };
    if ty.is_empty() {
        let n = report::list_pages(conn)?.len();
        return Ok(vec![Planned::Say(format!("มี {n} หน้ารายงาน บอกชนิดวิชวลได้ เช่น pivot, การ์ด, แท่ง"))]);
    }
    Ok(vec![Planned::Run(json!({
        "name": "create_visual",
        "args": {"type": ty, "title": clip(message, 60), "fields": {}},
        "confirmed": true
    }))])
}

fn plan_link(conn: &Connection) -> AppResult<Vec<Planned>> {
    let tables = model::list_tables(conn)?;
    if tables.len() < 2 {
        return Ok(vec![Planned::Say("ต้องมีอย่างน้อยสองตารางก่อนสร้างเส้นเชื่อม".into())]);
    }
    let a = &tables[0];
    let b = &tables[1];
    if let Some((c1, c2)) = tables::shared_column(a, b) {
        return Ok(vec![Planned::Run(json!({
            "name": "create_relationship",
            "args": {"fromTable": a.id, "fromCol": c1, "toTable": b.id, "toCol": c2},
            "confirmed": true
        }))]);
    }
    Ok(vec![Planned::Say(format!("ยังจับคู่คอลัมน์ของ {} กับ {} ไม่ได้ ลากคอลัมน์เองหรือระบุชื่อคอลัมน์", a.name, b.name))])
}

fn plan_rename(conn: &Connection, message: &str) -> AppResult<Vec<Planned>> {
    let tables = model::list_tables(conn)?;
    let Some(table) = tables.first() else {
        return Ok(vec![Planned::Say("ยังไม่มีตารางให้เปลี่ยนชื่อ".into())]);
    };
    let name = message.split("เป็น").nth(1).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
    if name.is_empty() {
        return Ok(vec![Planned::Say(format!("จะเปลี่ยนชื่อตารางไหน เป็นชื่ออะไร (ตอนนี้มี {})", table.name))]);
    }
    let target = tables.iter().find(|t| message.contains(&t.name)).unwrap_or(table);
    Ok(vec![Planned::Run(json!({"name": "rename_table", "args": {"table": target.id, "name": clip(name, 80)}, "confirmed": true}))])
}

fn plan_key(conn: &Connection, message: &str) -> AppResult<Vec<Planned>> {
    let tables = model::list_tables(conn)?;
    let Some(table) = tables.iter().find(|t| t.kind != "analysis").or(tables.first()) else {
        return Ok(vec![Planned::Say("ยังไม่มีตาราง".into())]);
    };
    let col = table.columns.iter().find(|c| message.contains(&c.name)).map(|c| c.name.clone());
    let Some(col) = col else {
        return Ok(vec![Planned::Say("ระบุชื่อคอลัมน์ที่จะใช้เป็นคีย์".into())]);
    };
    Ok(vec![Planned::Run(json!({"name": "set_key_column", "args": {"table": table.id, "column": col}, "confirmed": true}))])
}

fn plan_delete_visual(conn: &Connection) -> AppResult<Vec<Planned>> {
    let pages = report::list_pages(conn)?;
    let Some(page) = pages.first() else {
        return Ok(vec![Planned::Say("ยังไม่มีหน้ารายงาน".into())]);
    };
    let visuals = report::list_visuals(conn, &page.id)?;
    let Some(vis) = visuals.last() else {
        return Ok(vec![Planned::Say("หน้านี้ยังไม่มีวิชวล".into())]);
    };
    Ok(vec![Planned::Run(json!({"name": "delete_visual", "args": {"id": vis.id}, "confirmed": true}))])
}

fn outcome_text(name: &str, value: &Value) -> String {
    match name {
        "list_tables" => format!("มี {} ตาราง", value.as_array().map(|a| a.len()).unwrap_or(0)),
        "describe_table" => format!("ตาราง {} — {} แถว", value.get("name").and_then(|v| v.as_str()).unwrap_or(""), value.get("rowCount").and_then(|v| v.as_i64()).unwrap_or(0)),
        "create_relationship" => {
            let pct = value.get("matchPct").and_then(|v| v.as_f64()).unwrap_or(0.0);
            format!("สร้างเส้นเชื่อมแล้ว จับคู่ได้ {:.0}%", pct)
        }
        "create_analysis" | "run_analysis" | "add_ai_column" => value.get("message").and_then(|v| v.as_str()).unwrap_or("บันทึกตาราง Analysis แล้ว").to_string(),
        "create_visual" => format!("เพิ่ม{}แล้ว", value.get("type").and_then(|v| v.as_str()).unwrap_or("วิชวล")),
        "create_page" => format!("เพิ่มหน้า {} แล้ว", value.get("name").and_then(|v| v.as_str()).unwrap_or("")),
        "delete_visual" => "ลบวิชวลแล้ว".into(),
        "summarize_category" => "สรุปจำนวนต่อค่าแล้ว โดยไม่ส่งข้อความทิกเก็ต".into(),
        _ => "ทำรายการแล้ว".into(),
    }
}

fn compact(value: &Value) -> Value {
    let text = value.to_string();
    if text.chars().count() <= 1500 {
        return value.clone();
    }
    json!({"truncated": true})
}
