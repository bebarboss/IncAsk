//! เกณฑ์ต้นเหตุ (ผู้ใช้ / โปรแกรม) per project, set by the team:
//! 1. rules on source-file columns ("GroupClosureTxt เท่ากับ USER → ผู้ใช้"), first match wins, no AI;
//! 2. the category's fixed cause (can be turned off or put after the AI);
//! 3. the AI, judging with the team's own instructions and, optionally, extra source columns sent
//!    along with each ticket (only the ones the team chose — they go to the Gateway).
//!
//! Saved as JSON in the project's `prefs` under `cause_config`.

use crate::errors::{AppError, AppResult};
use crate::results::CAUSES;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const PREF: &str = "cause_config";
pub const OPS: [&str; 4] = ["eq", "contains", "starts", "empty"];
const MAX_RULES: usize = 50;
const MAX_INSTRUCTIONS: usize = 3000;
const CONTEXT_CHARS: usize = 300;
pub const MAX_FIELDS: usize = 10;
const MAX_VALUE: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// source-file column
    pub col: String,
    /// eq | contains | starts | empty — case-insensitive, trimmed
    pub op: String,
    #[serde(default)]
    pub value: String,
    /// user | program | unclear
    pub cause: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CauseConfig {
    /// the team's own definition of ผู้ใช้ / โปรแกรม for the AI; empty = the built-in one
    pub instructions: String,
    /// source-file columns sent with each ticket to help the AI judge ต้นเหตุ
    pub context_cols: Vec<String>,
    pub rules: Vec<Rule>,
    /// a category's fixed cause comes before the AI's answer (else after it)
    pub category_first: bool,
    /// คอลัมน์เพิ่มเติม: extra result columns filled by rules and/or the AI
    pub fields: Vec<ExtraField>,
}

/// One extra result column ("verify", "ผลกระทบ", …). Rules on source columns are checked first;
/// when none matches, the AI answers (`ai`) following `instruction`, or `default` is used.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtraField {
    pub name: String,
    pub rules: Vec<FieldRule>,
    pub ai: bool,
    /// what the AI should put in this column (AI mode)
    pub instruction: String,
    /// value when no rule matches (rule mode), or when the AI leaves it out
    pub default: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldRule {
    pub col: String,
    pub op: String,
    pub value: String,
    pub output: String,
}

/// name → value
pub type Extra = std::collections::BTreeMap<String, String>;

impl Default for CauseConfig {
    fn default() -> Self {
        CauseConfig { instructions: String::new(), context_cols: vec![], rules: vec![], category_first: true, fields: vec![] }
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

/// One condition on a source column. `value` may list alternatives with "|" ("incident|inc").
pub fn cond_matches(col: &str, op: &str, value: &str, source: &Map<String, Value>) -> bool {
    let cell = text_of(source.get(col)).to_lowercase();
    if op == "empty" {
        return cell.is_empty();
    }
    value.split('|').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).any(|want| match op {
        "eq" => cell == want,
        "contains" => cell.contains(&want),
        "starts" => cell.starts_with(&want),
        _ => false,
    })
}

impl Rule {
    pub fn matches(&self, source: &Map<String, Value>) -> bool {
        cond_matches(&self.col, &self.op, &self.value, source)
    }
}

impl ExtraField {
    pub fn rule_value(&self, source: &Map<String, Value>) -> Option<String> {
        self.rules.iter().find(|r| cond_matches(&r.col, &r.op, &r.value, source)).map(|r| r.output.clone())
    }
}

/// Clean an AI answer for one extra column: text only, one line, at most MAX_VALUE chars.
pub fn clean_value(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_VALUE).collect();
    (!s.is_empty()).then_some(s)
}

impl CauseConfig {
    /// index of the first matching rule
    pub fn rule_index(&self, source: &Map<String, Value>) -> Option<usize> {
        self.rules.iter().position(|r| r.matches(source))
    }
    pub fn rule_cause(&self, source: &Map<String, Value>) -> Option<String> {
        self.rule_index(source).map(|i| self.rules[i].cause.clone())
    }
    /// The final ต้นเหตุ: rule › (category › AI | AI › category).
    pub fn decide(&self, rule: Option<String>, category: Option<String>, ai: Option<String>) -> Option<String> {
        rule.or(if self.category_first { category.or(ai) } else { ai.or(category) })
    }
    /// Appended to a ticket's text for the AI: "ข้อมูลประกอบ: Solution: …; ClosureCode: …".
    pub fn context_text(&self, source: &Map<String, Value>) -> String {
        let parts: Vec<String> = self
            .context_columns(source.keys())
            .iter()
            .filter_map(|c| {
                let v = text_of(source.get(c));
                (!v.is_empty()).then(|| format!("{c}: {}", v.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(CONTEXT_CHARS).collect::<String>()))
            })
            .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!("\nข้อมูลประกอบ: {}", parts.join("; "))
        }
    }
    /// Source columns sent with the ticket: the chosen ones, then every column the instructions name
    /// (e.g. "ตรวจสอบ column Solution …" sends Solution). Names shorter than 3 characters are ignored.
    pub fn context_columns<'a>(&self, columns: impl IntoIterator<Item = &'a String>) -> Vec<String> {
        let mut out: Vec<String> = self.context_cols.clone();
        let text = self.instructions.to_lowercase();
        if !text.trim().is_empty() {
            for c in columns {
                let n = c.trim().to_lowercase();
                if n.chars().count() >= 3 && text.contains(&n) && !out.iter().any(|x| x.eq_ignore_ascii_case(c)) {
                    out.push(c.clone());
                }
            }
        }
        out
    }
    /// the extra columns the AI is asked to fill
    pub fn ai_fields(&self) -> Vec<&ExtraField> {
        self.fields.iter().filter(|f| f.ai).collect()
    }
    /// Values of every extra column: rule › AI answer › default.
    pub fn decide_extra(&self, source: &Map<String, Value>, ai: &Extra) -> Extra {
        let mut out = Extra::new();
        for f in &self.fields {
            let v = f.rule_value(source).or_else(|| if f.ai { ai.get(&f.name).cloned() } else { None }).unwrap_or_else(|| f.default.clone());
            if !v.is_empty() {
                out.insert(f.name.clone(), v);
            }
        }
        // columns the AI added because the instructions asked for them
        for (k, v) in ai {
            if !self.fields.iter().any(|f| f.name.eq_ignore_ascii_case(k)) && !v.is_empty() {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }
    /// Part of the cache key: answers given under other instructions/columns are not reused.
    pub fn key_extra(&self) -> String {
        let ai: Vec<String> = self.ai_fields().iter().map(|f| format!("{}\u{2}{}", f.name, f.instruction.trim())).collect();
        if self.instructions.trim().is_empty() && self.context_cols.is_empty() && ai.is_empty() {
            return String::new();
        }
        let mut raw = format!("{}\n{}", self.instructions.trim(), self.context_cols.join("\u{1}"));
        if !ai.is_empty() {
            raw.push_str(&format!("\nfields:{}", ai.join("\u{1}")));
        }
        let h = Sha256::digest(raw.as_bytes());
        format!("\ncause-rules:{}", &hex::encode(h)[..16])
    }
}

pub fn load(conn: &Connection) -> CauseConfig {
    crate::db::get_pref(conn, PREF).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Validate, tidy and save.
pub fn save(conn: &Connection, cfg: &CauseConfig) -> AppResult<CauseConfig> {
    let mut c = cfg.clone();
    c.instructions = c.instructions.trim().to_string();
    if c.instructions.chars().count() > MAX_INSTRUCTIONS {
        return Err(AppError::new("too_long", format!("คำอธิบายเกณฑ์ยาวเกิน {MAX_INSTRUCTIONS} ตัวอักษร")));
    }
    c.context_cols.retain(|x| !x.trim().is_empty());
    c.context_cols.dedup();
    if c.rules.len() > MAX_RULES {
        return Err(AppError::new("too_many", format!("ตั้งกฎได้ไม่เกิน {MAX_RULES} ข้อ")));
    }
    for (i, r) in c.rules.iter_mut().enumerate() {
        r.col = r.col.trim().to_string();
        r.value = r.value.trim().to_string();
        let n = i + 1;
        if r.col.is_empty() {
            return Err(AppError::new("invalid_rule", format!("กฎข้อ {n}: เลือกคอลัมน์ก่อน")));
        }
        if !OPS.contains(&r.op.as_str()) {
            return Err(AppError::new("invalid_rule", format!("กฎข้อ {n}: เงื่อนไขไม่ถูกต้อง")));
        }
        if r.op != "empty" && r.value.is_empty() {
            return Err(AppError::new("invalid_rule", format!("กฎข้อ {n}: ใส่ค่าที่จะเทียบ")));
        }
        if !CAUSES.contains(&r.cause.as_str()) {
            return Err(AppError::new("invalid_rule", format!("กฎข้อ {n}: เลือกต้นเหตุ")));
        }
    }
    if c.fields.len() > MAX_FIELDS {
        return Err(AppError::new("too_many", format!("เพิ่มคอลัมน์ได้ไม่เกิน {MAX_FIELDS} คอลัมน์")));
    }
    let mut names = std::collections::HashSet::new();
    for f in c.fields.iter_mut() {
        f.name = f.name.split_whitespace().collect::<Vec<_>>().join(" ");
        f.instruction = f.instruction.trim().to_string();
        f.default = f.default.trim().to_string();
        let name = f.name.clone();
        if name.is_empty() {
            return Err(AppError::new("invalid_field", "ตั้งชื่อคอลัมน์เพิ่มเติมก่อน"));
        }
        if name.chars().count() > 60 || !names.insert(name.to_lowercase()) {
            return Err(AppError::new("invalid_field", format!("ชื่อคอลัมน์ \"{name}\" ซ้ำหรือยาวเกิน 60 ตัวอักษร")));
        }
        if f.ai && f.instruction.is_empty() {
            return Err(AppError::new("invalid_field", format!("คอลัมน์ \"{name}\": บอก AI ว่าต้องใส่อะไร")));
        }
        if f.instruction.chars().count() > MAX_INSTRUCTIONS {
            return Err(AppError::new("too_long", format!("คำสั่งของคอลัมน์ \"{name}\" ยาวเกิน {MAX_INSTRUCTIONS} ตัวอักษร")));
        }
        if f.rules.len() > MAX_RULES {
            return Err(AppError::new("too_many", format!("คอลัมน์ \"{name}\": ตั้งกฎได้ไม่เกิน {MAX_RULES} ข้อ")));
        }
        for (i, r) in f.rules.iter_mut().enumerate() {
            r.col = r.col.trim().to_string();
            r.value = r.value.trim().to_string();
            r.output = r.output.trim().to_string();
            let n = i + 1;
            if r.col.is_empty() {
                return Err(AppError::new("invalid_rule", format!("คอลัมน์ \"{name}\" กฎข้อ {n}: เลือกคอลัมน์ก่อน")));
            }
            if !OPS.contains(&r.op.as_str()) {
                return Err(AppError::new("invalid_rule", format!("คอลัมน์ \"{name}\" กฎข้อ {n}: เงื่อนไขไม่ถูกต้อง")));
            }
            if r.op != "empty" && r.value.is_empty() {
                return Err(AppError::new("invalid_rule", format!("คอลัมน์ \"{name}\" กฎข้อ {n}: ใส่ค่าที่จะเทียบ")));
            }
        }
    }
    crate::db::set_pref(conn, PREF, &serde_json::to_string(&c)?)?;
    Ok(c)
}

/// The extra columns' values as stored: `human` (values a person typed) wins over `decided`.
pub fn merge_human(decided: &Extra, human: &Extra) -> Extra {
    let mut out = decided.clone();
    for (k, v) in human {
        if v.is_empty() {
            out.remove(k);
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

pub fn parse_extra(json: Option<&str>) -> Extra {
    json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default()
}

/// `None` for an empty map, so the column stays NULL
pub fn extra_json(e: &Extra) -> Option<String> {
    (!e.is_empty()).then(|| serde_json::to_string(e).unwrap_or_default())
}

struct Classified {
    id: String,
    service: String,
    source: String,
    fields: Option<String>,
    ai_cause: Option<String>,
    cause: Option<String>,
    edited_by: Option<String>,
    extra: Option<String>,
    ai_extra: Option<String>,
    human_extra: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    /// tickets whose ต้นเหตุ changed
    pub changed: usize,
    /// tickets each rule decided (same order as the rules)
    pub by_rule: Vec<usize>,
    /// tickets a person edited — ต้นเหตุ left alone
    pub skipped_human: usize,
    /// tickets whose extra columns changed
    pub extra_changed: usize,
    /// per extra column: tickets that got a value from a rule
    pub by_field: Vec<usize>,
}

/// Re-decide ต้นเหตุ and the extra columns for every classified ticket from the rules, the
/// category's fixed cause and the AI's earlier answers — no AI call. A ต้นเหตุ a person set is left
/// alone, and so is any extra value a person typed. `dry_run` only counts.
pub fn apply_existing(conn: &mut Connection, dry_run: bool) -> AppResult<ApplyResult> {
    let cfg = load(conn);
    let services = crate::classify::load_services(conn)?;
    let rows: Vec<Classified> = {
        let mut st = conn.prepare(
            "SELECT t.id, t.service, t.source_json, c.fields_json, c.ai_cause, c.cause, c.edited_by, c.extra_json, c.ai_extra_json, c.human_extra_json
             FROM tickets t JOIN classifications c ON c.ticket_id = t.id
             WHERE c.source NOT IN ('error', 'unknown_service')",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(Classified {
                    id: r.get(0)?,
                    service: r.get(1)?,
                    source: r.get(2)?,
                    fields: r.get(3)?,
                    ai_cause: r.get(4)?,
                    cause: r.get(5)?,
                    edited_by: r.get(6)?,
                    extra: r.get(7)?,
                    ai_extra: r.get(8)?,
                    human_extra: r.get(9)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        v
    };
    let mut res = ApplyResult { by_rule: vec![0; cfg.rules.len()], by_field: vec![0; cfg.fields.len()], ..Default::default() };
    let tx = conn.transaction()?;
    {
        let mut up = tx.prepare("UPDATE classifications SET cause = ?1 WHERE ticket_id = ?2")?;
        let mut up_extra = tx.prepare("UPDATE classifications SET extra_json = ?1 WHERE ticket_id = ?2")?;
        for row in rows {
            let source: Map<String, Value> = serde_json::from_str(&row.source).unwrap_or_default();
            // extra columns
            for (i, f) in cfg.fields.iter().enumerate() {
                if f.rule_value(&source).is_some() {
                    res.by_field[i] += 1;
                }
            }
            let extra = merge_human(&cfg.decide_extra(&source, &parse_extra(row.ai_extra.as_deref())), &parse_extra(row.human_extra.as_deref()));
            if extra != parse_extra(row.extra.as_deref()) {
                res.extra_changed += 1;
                if !dry_run {
                    up_extra.execute(params![extra_json(&extra), row.id])?;
                }
            }
            // ต้นเหตุ
            let idx = cfg.rule_index(&source);
            if let Some(i) = idx {
                res.by_rule[i] += 1;
            }
            if row.edited_by.is_some() {
                res.skipped_human += 1;
                continue;
            }
            let values = row.fields.as_deref().and_then(|j| serde_json::from_str::<crate::taxonomy::Values>(j).ok());
            let cat = services.get(&row.service).and_then(|s| s.category_cause(values.as_ref()));
            let new = cfg.decide(idx.map(|i| cfg.rules[i].cause.clone()), cat, row.ai_cause);
            if new != row.cause {
                res.changed += 1;
                if !dry_run {
                    up.execute(params![new, row.id])?;
                }
            }
        }
    }
    if dry_run {
        tx.rollback()?;
    } else {
        tx.commit()?;
    }
    Ok(res)
}

/// A person sets one extra column of some tickets; an empty value clears what they typed (the
/// rule / AI value comes back).
/// Names of the extra result columns: the configured ones, then those the AI added because the
/// instructions asked for them (most used first).
pub fn extra_columns(conn: &Connection) -> AppResult<Vec<String>> {
    let mut out: Vec<String> = load(conn).fields.into_iter().map(|f| f.name).collect();
    let mut st = conn.prepare(
        "SELECT j.key FROM classifications c, json_each(c.extra_json) j
         WHERE c.extra_json IS NOT NULL AND json_valid(c.extra_json) GROUP BY j.key ORDER BY COUNT(*) DESC, j.key",
    )?;
    for k in st.query_map([], |r| r.get::<_, String>(0))? {
        let k = k?;
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&k)) {
            out.push(k);
        }
    }
    Ok(out)
}

pub fn set_extra(conn: &mut Connection, ticket_ids: &[String], name: &str, value: &str) -> AppResult<usize> {
    let cfg = load(conn);
    if !extra_columns(conn)?.iter().any(|f| f == name) {
        return Err(AppError::new("invalid_field", format!("ไม่มีคอลัมน์ \"{name}\" ในผลลัพธ์")));
    }
    let value: String = value.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_VALUE).collect();
    let tx = conn.transaction()?;
    let mut n = 0;
    for id in ticket_ids {
        let row: Option<(String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT t.source_json, c.ai_extra_json, c.human_extra_json FROM tickets t JOIN classifications c ON c.ticket_id = t.id
                 WHERE t.id = ?1 AND c.source NOT IN ('error', 'unknown_service')",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        let Some((src, ai, human)) = row else { continue };
        let source: Map<String, Value> = serde_json::from_str(&src).unwrap_or_default();
        let mut human = parse_extra(human.as_deref());
        if value.is_empty() {
            human.remove(name);
        } else {
            human.insert(name.to_string(), value.clone());
        }
        let extra = merge_human(&cfg.decide_extra(&source, &parse_extra(ai.as_deref())), &human);
        n += tx.execute(
            "UPDATE classifications SET extra_json = ?1, human_extra_json = ?2 WHERE ticket_id = ?3",
            params![extra_json(&extra), extra_json(&human), id],
        )?;
    }
    tx.commit()?;
    if n == 0 && !ticket_ids.is_empty() {
        return Err(AppError::new("not_classified", "ทิกเก็ตนี้ยังไม่ได้จัดหมวด — จัดหมวดก่อนแล้วค่อยแก้"));
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect()
    }
    fn rule(col: &str, op: &str, value: &str, cause: &str) -> Rule {
        Rule { col: col.into(), op: op.into(), value: value.into(), cause: cause.into() }
    }

    #[test]
    fn rules_match_in_order_case_insensitive() {
        let cfg = CauseConfig {
            rules: vec![rule("ClosureCode", "contains", "incident", "program"), rule("GroupClosureTxt", "eq", "user", "user"), rule("GroupClosureTxt", "empty", "", "unclear")],
            ..Default::default()
        };
        let s = src(&[("ClosureCode", "HD-ตรวจสอบและเปิด INCIDENT"), ("GroupClosureTxt", "USER")]);
        assert_eq!(cfg.rule_cause(&s).as_deref(), Some("program")); // first match wins
        assert_eq!(cfg.rule_cause(&src(&[("GroupClosureTxt", " User ")])).as_deref(), Some("user"));
        assert_eq!(cfg.rule_cause(&src(&[("Other", "x")])).as_deref(), Some("unclear")); // missing column = empty
        assert_eq!(cfg.rule_cause(&src(&[("GroupClosureTxt", "PROGRAM/SOFTWARE")])), None);
    }

    #[test]
    fn decision_order_and_context() {
        let mut cfg = CauseConfig { context_cols: vec!["Solution".into(), "Empty".into()], ..Default::default() };
        let (r, c, a) = (Some("unclear".to_string()), Some("user".to_string()), Some("program".to_string()));
        assert_eq!(cfg.decide(r.clone(), c.clone(), a.clone()), r);
        assert_eq!(cfg.decide(None, c.clone(), a.clone()), c);
        cfg.category_first = false;
        assert_eq!(cfg.decide(None, c.clone(), a.clone()), a);
        assert_eq!(cfg.decide(None, c.clone(), None), c);
        let t = cfg.context_text(&src(&[("Solution", "แนะนำ\n ล้างแคช"), ("Empty", " ")]));
        assert_eq!(t, "\nข้อมูลประกอบ: Solution: แนะนำ ล้างแคช");
        // a column named in the instructions is sent too, without ticking it
        let named = CauseConfig { instructions: "ถ้า solution อ้าง INC ใส่ verify".into(), ..Default::default() };
        let t = named.context_text(&src(&[("Solution", "เปิด INC01"), ("Phone", "081")]));
        assert_eq!(t, "\nข้อมูลประกอบ: Solution: เปิด INC01");
        // a column the AI added on its own is kept next to the configured ones
        let ai: Extra = [("verify".to_string(), "User".to_string())].into_iter().collect();
        assert_eq!(named.decide_extra(&src(&[]), &ai).get("verify").map(String::as_str), Some("User"));
        assert!(!cfg.key_extra().is_empty());
        assert!(CauseConfig::default().key_extra().is_empty());
    }

    #[test]
    fn save_validates_and_apply_redecides_without_ai() {
        let dir = tempfile::tempdir().unwrap();
        let (_p, mut c) = crate::export::testdata::project(dir.path(), "A");
        assert_eq!(load(&c), CauseConfig::default());
        let bad = CauseConfig { rules: vec![rule("ช่องทาง", "eq", "", "user")], ..Default::default() };
        assert_eq!(save(&c, &bad).unwrap_err().code, "invalid_rule");
        // testdata: k1 (ai, ช่องทาง=โทร, cause program), k2 (human, edited_by NULL in testdata), k3 pending
        let cfg = CauseConfig { rules: vec![rule("ช่องทาง", "eq", "โทร", "user")], ..Default::default() };
        save(&c, &cfg).unwrap();
        assert_eq!(load(&c).rules.len(), 1);
        let dry = apply_existing(&mut c, true).unwrap();
        assert_eq!((dry.changed, dry.by_rule.clone()), (2, vec![2]));
        let n: i64 = c.query_row("SELECT COUNT(*) FROM classifications WHERE cause='user'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0); // dry run wrote nothing
        c.execute("UPDATE classifications SET edited_by='คน' WHERE ticket_id='k2'", []).unwrap();
        let r = apply_existing(&mut c, false).unwrap();
        assert_eq!((r.changed, r.skipped_human), (1, 1));
        let k1: String = c.query_row("SELECT cause FROM classifications WHERE ticket_id='k1'", [], |r| r.get(0)).unwrap();
        assert_eq!(k1, "user");
        // remove the rule → back to the AI's answer
        save(&c, &CauseConfig::default()).unwrap();
        apply_existing(&mut c, false).unwrap();
        let k1: String = c.query_row("SELECT cause FROM classifications WHERE ticket_id='k1'", [], |r| r.get(0)).unwrap();
        assert_eq!(k1, "program");
    }

    #[test]
    fn extra_columns_rules_ai_default_and_human() {
        let f = ExtraField { name: "verify".into(), rules: vec![FieldRule { col: "Solution".into(), op: "contains".into(), value: "incident | inc".into(), output: "รอตรวจสอบ".into() }], ai: false, instruction: String::new(), default: "User".into() };
        let ai_f = ExtraField { name: "ผลกระทบ".into(), ai: true, instruction: "สาขาใช้งานไม่ได้ไหม".into(), default: "-".into(), ..Default::default() };
        let cfg = CauseConfig { fields: vec![f.clone(), ai_f], ..Default::default() };
        let ai: Extra = [("ผลกระทบ".to_string(), "สูง".to_string())].into_iter().collect();
        let got = cfg.decide_extra(&src(&[("Solution", "เปิด INC0012 ให้ทีมระบบ")]), &ai);
        assert_eq!(got.get("verify").map(String::as_str), Some("รอตรวจสอบ")); // "|" = any of
        assert_eq!(got.get("ผลกระทบ").map(String::as_str), Some("สูง"));
        let got = cfg.decide_extra(&src(&[("Solution", "แนะนำให้ล้างแคช")]), &Extra::new());
        assert_eq!((got["verify"].as_str(), got["ผลกระทบ"].as_str()), ("User", "-"));
        assert!(!cfg.key_extra().is_empty()); // an AI column changes the cache key
        assert!(CauseConfig { fields: vec![f], ..Default::default() }.key_extra().is_empty()); // rule-only does not

        let dir = tempfile::tempdir().unwrap();
        let (_p, mut c) = crate::export::testdata::project(dir.path(), "A");
        let dup = CauseConfig { fields: vec![ExtraField { name: "x".into(), ..Default::default() }, ExtraField { name: " X ".into(), ..Default::default() }], ..Default::default() };
        assert_eq!(save(&c, &dup).unwrap_err().code, "invalid_field");
        let no_instr = CauseConfig { fields: vec![ExtraField { name: "x".into(), ai: true, ..Default::default() }], ..Default::default() };
        assert_eq!(save(&c, &no_instr).unwrap_err().code, "invalid_field");
        let cfg = CauseConfig { fields: vec![ExtraField { name: "ช่อง".into(), rules: vec![FieldRule { col: "ช่องทาง".into(), op: "eq".into(), value: "โทร".into(), output: "โทรเข้า".into() }], default: "อื่น".into(), ..Default::default() }], ..Default::default() };
        save(&c, &cfg).unwrap();
        let dry = apply_existing(&mut c, true).unwrap();
        assert_eq!(dry.extra_changed, 2); // k1, k2 classified; k3 pending
        apply_existing(&mut c, false).unwrap();
        let get = |c: &Connection, id: &str| -> Option<String> { c.query_row("SELECT extra_json FROM classifications WHERE ticket_id=?1", [id], |r| r.get(0)).unwrap() };
        assert_eq!(get(&c, "k1").as_deref(), Some(r#"{"ช่อง":"โทรเข้า"}"#));
        // a person's value wins and survives re-applying; empty clears it
        assert_eq!(set_extra(&mut c, &["k1".into()], "ช่อง", "ตรวจแล้ว").unwrap(), 1);
        apply_existing(&mut c, false).unwrap();
        assert_eq!(get(&c, "k1").as_deref(), Some(r#"{"ช่อง":"ตรวจแล้ว"}"#));
        set_extra(&mut c, &["k1".into()], "ช่อง", " ").unwrap();
        assert_eq!(get(&c, "k1").as_deref(), Some(r#"{"ช่อง":"โทรเข้า"}"#));
        assert_eq!(set_extra(&mut c, &["k1".into()], "ไม่มี", "x").unwrap_err().code, "invalid_field");
        assert!(set_extra(&mut c, &["k3".into()], "ช่อง", "x").is_err()); // not classified
        let rows = crate::results::query(&c, &crate::results::Query { limit: 10, filters: vec![crate::results::ColumnFilter { key: "ext:ช่อง".into(), value: "โทรเข้า".into() }], ..Default::default() }).unwrap();
        assert!(rows.total >= 1 && rows.rows.iter().all(|r| r.extra.get("ช่อง").map(String::as_str) == Some("โทรเข้า")));
    }
}
