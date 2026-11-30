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
}

impl Default for CauseConfig {
    fn default() -> Self {
        CauseConfig { instructions: String::new(), context_cols: vec![], rules: vec![], category_first: true }
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

impl Rule {
    pub fn matches(&self, source: &Map<String, Value>) -> bool {
        let cell = text_of(source.get(&self.col)).to_lowercase();
        let want = self.value.trim().to_lowercase();
        match self.op.as_str() {
            "eq" => cell == want,
            "contains" => !want.is_empty() && cell.contains(&want),
            "starts" => !want.is_empty() && cell.starts_with(&want),
            "empty" => cell.is_empty(),
            _ => false,
        }
    }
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
    /// Appended to a ticket's text for the AI: "ข้อมูลประกอบต้นเหตุ: Solution: …; ClosureCode: …".
    pub fn context_text(&self, source: &Map<String, Value>) -> String {
        let parts: Vec<String> = self
            .context_cols
            .iter()
            .filter_map(|c| {
                let v = text_of(source.get(c));
                (!v.is_empty()).then(|| format!("{c}: {}", v.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(CONTEXT_CHARS).collect::<String>()))
            })
            .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!("\nข้อมูลประกอบต้นเหตุ: {}", parts.join("; "))
        }
    }
    /// Part of the cache key: answers given under other instructions/columns are not reused.
    pub fn key_extra(&self) -> String {
        if self.instructions.trim().is_empty() && self.context_cols.is_empty() {
            return String::new();
        }
        let h = Sha256::digest(format!("{}\n{}", self.instructions.trim(), self.context_cols.join("\u{1}")).as_bytes());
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
    crate::db::set_pref(conn, PREF, &serde_json::to_string(&c)?)?;
    Ok(c)
}

/// (ticket id, service, source json, fields json, ai cause, cause, edited by)
type Classified = (String, String, String, Option<String>, Option<String>, Option<String>, Option<String>);

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    /// tickets whose ต้นเหตุ changed
    pub changed: usize,
    /// tickets each rule decided (same order as the rules)
    pub by_rule: Vec<usize>,
    /// tickets a person edited — left alone
    pub skipped_human: usize,
}

/// Re-decide ต้นเหตุ for every classified ticket from the rules, the category's fixed cause and the
/// AI's earlier answer — no AI call. Tickets a person edited are left alone. `dry_run` only counts.
pub fn apply_existing(conn: &mut Connection, dry_run: bool) -> AppResult<ApplyResult> {
    let cfg = load(conn);
    let services = crate::classify::load_services(conn)?;
    let rows: Vec<Classified> = {
        let mut st = conn.prepare(
            "SELECT t.id, t.service, t.source_json, c.fields_json, c.ai_cause, c.cause, c.edited_by FROM tickets t JOIN classifications c ON c.ticket_id = t.id
             WHERE c.source NOT IN ('error', 'unknown_service')",
        )?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?.collect::<Result<_, _>>()?;
        v
    };
    let mut res = ApplyResult { by_rule: vec![0; cfg.rules.len()], ..Default::default() };
    let tx = conn.transaction()?;
    {
        let mut up = tx.prepare("UPDATE classifications SET cause = ?1 WHERE ticket_id = ?2")?;
        for (id, service, src, fields, ai, cur, edited_by) in rows {
            let source: Map<String, Value> = serde_json::from_str(&src).unwrap_or_default();
            let idx = cfg.rule_index(&source);
            if let Some(i) = idx {
                res.by_rule[i] += 1;
            }
            if edited_by.is_some() {
                res.skipped_human += 1;
                continue;
            }
            let values = fields.as_deref().and_then(|j| serde_json::from_str::<crate::taxonomy::Values>(j).ok());
            let cat = services.get(&service).and_then(|s| s.category_cause(values.as_ref()));
            let new = cfg.decide(idx.map(|i| cfg.rules[i].cause.clone()), cat, ai);
            if new != cur {
                res.changed += 1;
                if !dry_run {
                    up.execute(params![new, id])?;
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
        assert_eq!(t, "\nข้อมูลประกอบต้นเหตุ: Solution: แนะนำ ล้างแคช");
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
}
