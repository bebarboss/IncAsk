//! Prompt for one batch of tickets of ONE service (SPEC §6.1).

use crate::taxonomy::{TaxonomyRow, Values};
use serde::Serialize;

/// A category as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cat {
    pub code: String,
    pub values: Values,
    pub description: String,
    pub examples: String,
    /// fixed ต้นเหตุ of this category, if set
    pub cause: Option<String>,
}

impl Cat {
    pub fn from_row(r: &TaxonomyRow) -> Cat {
        Cat { code: r.code.clone(), values: r.values.clone(), description: r.description.clone(), examples: r.examples.clone(), cause: r.cause.clone() }
    }
    pub fn label(&self, columns: &[String]) -> String {
        columns.iter().map(|c| self.values.get(c).map(|s| s.as_str()).unwrap_or("")).collect::<Vec<_>>().join(" › ")
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "/")
}

/// `team` = what the team typed in "คำสั่งเพิ่มเติมถึง AI" (empty = nothing added). It comes after
/// the built-in rules and wins where they disagree; the output format stays fixed.
/// `extra` = (name, instruction) of the extra columns the AI fills, as `"extra":{name: value}`.
pub fn system_prompt(service: &str, columns: &[String], cats: &[Cat], few_shot: &[(String, String)], team: &str, extra: &[(String, String)]) -> String {
    let team = match team.trim() {
        "" => String::new(),
        t => format!(
            "\nคำสั่งเพิ่มเติมจากทีม (ถ้าขัดกับข้อด้านบน ให้ทำตามคำสั่งนี้ · แต่ต้องตอบตามรูปแบบ JSON และใช้เฉพาะ code ในรายการเสมอ):\n{t}\n\
             ถ้าคำสั่งของทีมขอให้เพิ่มหรือใส่คอลัมน์ในผลลัพธ์ ให้ตอบค่าของคอลัมน์นั้นใน \"extra\" ของทุกทิกเก็ต เช่น \"extra\":{{\"verify\":\"User\"}} \
             ใช้ชื่อคอลัมน์ตามที่ทีมเขียนทุกตัวอักษร ค่าเป็นข้อความสั้นตามที่ทีมกำหนด · ถ้าทีมไม่ได้ขอคอลัมน์ ไม่ต้องมี extra\n"
        ),
    };
    let (extra_rule, extra_example) = if extra.is_empty() {
        (String::new(), String::new())
    } else {
        let lines: Vec<String> = extra.iter().map(|(n, i)| format!("- \"{}\": {}", n.replace('"', "'"), one_line(i))).collect();
        let ex: Vec<String> = extra.iter().map(|(n, _)| format!("{}:\"...\"", serde_json::to_string(n).unwrap_or_default())).collect();
        (
            format!("extra คือคอลัมน์เพิ่มเติมที่ทีมขอ ตอบเป็นข้อความสั้นหนึ่งค่าต่อคอลัมน์ ใช้ชื่อคอลัมน์ตามนี้ทุกตัวอักษร:\n{}\n", lines.join("\n")),
            format!(",\"extra\":{{{}}}", ex.join(",")),
        )
    };
    let mut s = format!(
        "คุณคือผู้จัดหมวดหมู่ทิกเก็ตปัญหาของลูกค้าสำหรับเซอร์วิส \"{service}\"\n\
         เลือกหมวดให้แต่ละทิกเก็ตจาก \"รายการหมวดหมู่\" ด้านล่างเท่านั้น ห้ามสร้างหมวดใหม่ ห้ามแก้ตัวสะกด\n\
         ถ้าไม่มีหมวดไหนตรง ให้ใช้แถวที่เป็น \"อื่นๆ\" ถ้ามี ถ้าไม่มีให้ตอบ null และ confidence ต่ำ\n\
         ถ้าท้ายข้อความทิกเก็ตมี \"ข้อมูลประกอบ\" (คอลัมน์อื่นจากไฟล์ เช่น Solution) ให้ใช้ประกอบการตอบ\n\
         confidence คือความมั่นใจ 0–1 ของหมวด · reason สั้นไม่เกิน 1 ประโยค ภาษาไทย\n\
         {extra_rule}\
         ตอบเป็น JSON ตาม schema เท่านั้น ไม่มีข้อความอื่น: {{\"results\":[{{\"id\":\"r1\",\"code\":\"C01\",\"confidence\":0.92,\"reason\":\"...\"{extra_example}}}]}}\n\
         {team}\n\
         รายการหมวดหมู่ (code | {} | คำอธิบาย | ตัวอย่าง):\n",
        columns.join(" | ")
    );
    for c in cats {
        let vals: Vec<String> = columns.iter().map(|col| one_line(c.values.get(col).map(|v| v.as_str()).unwrap_or(""))).collect();
        s.push_str(&format!("{} | {} | {} | {}\n", c.code, vals.join(" | "), one_line(&c.description), one_line(&c.examples)));
    }
    if !few_shot.is_empty() {
        s.push_str("\nตัวอย่างที่คนตรวจแล้ว (ข้อความ → code):\n");
        for (text, code) in few_shot {
            let t: String = one_line(text).chars().take(300).collect();
            s.push_str(&format!("{t} → {code}\n"));
        }
    }
    s
}

#[derive(Serialize)]
struct Item<'a> {
    id: &'a str,
    text: &'a str,
}

#[derive(Serialize)]
struct UserMsg<'a> {
    tickets: Vec<Item<'a>>,
}

/// `{"tickets":[{"id":"r1","text":"…"}]}` — short internal ids, never real ticket numbers.
pub fn user_message(items: &[(String, String)]) -> String {
    serde_json::to_string(&UserMsg { tickets: items.iter().map(|(id, text)| Item { id, text }).collect() }).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(code: &str, a: &str, b: &str, d: &str) -> Cat {
        Cat {
            code: code.into(),
            values: [("หัวข้อหลัก".to_string(), a.to_string()), ("หัวข้อย่อย".to_string(), b.to_string())].into_iter().collect(),
            description: d.into(),
            examples: "เน็ตหลุดทุกคืน".into(),
            cause: None,
        }
    }

    #[test]
    fn system_prompt_lists_codes_columns_and_examples() {
        let cols = vec!["หัวข้อหลัก".to_string(), "หัวข้อย่อย".to_string()];
        let cats = vec![cat("C01", "การเชื่อมต่อ", "เน็ตหลุดเป็นช่วง", "ใช้งานได้แต่หลุด | เป็นระยะ"), cat("C02", "อื่นๆ", "อื่นๆ", "")];
        let s = system_prompt("Internet", &cols, &cats, &[("หัวข้อ: เน็ตช้า".into(), "C01".into())], "", &[]);
        assert!(s.contains("สำหรับเซอร์วิส \"Internet\""));
        assert!(s.contains("code | หัวข้อหลัก | หัวข้อย่อย | คำอธิบาย | ตัวอย่าง"));
        assert!(s.contains("C01 | การเชื่อมต่อ | เน็ตหลุดเป็นช่วง | ใช้งานได้แต่หลุด / เป็นระยะ | เน็ตหลุดทุกคืน"));
        assert!(s.contains("หัวข้อ: เน็ตช้า → C01"));
        assert!(!s.contains("cause") && s.contains(r#"{"id":"r1","code":"C01","confidence":0.92"#));
        let custom = system_prompt("Internet", &cols, &cats, &[], "เปิด Incident = program", &[("verify".into(), "ถ้า Solution อ้าง incident ใส่ รอตรวจสอบ\nไม่งั้น User".into())]);
        assert!(custom.contains("- \"verify\": ถ้า Solution อ้าง incident ใส่ รอตรวจสอบ ไม่งั้น User"));
        assert!(custom.contains(r#""reason":"...","extra":{"verify":"..."}}]}"#));
        assert!(!s.contains("extra"));
        assert!(custom.contains("คำสั่งเพิ่มเติมจากทีม") && custom.contains("\nเปิด Incident = program\n") && custom.contains("\"extra\":{\"verify\":\"User\"}"));
        assert!(!s.contains("คำสั่งเพิ่มเติมจากทีม"));
        assert_eq!(cats[0].label(&cols), "การเชื่อมต่อ › เน็ตหลุดเป็นช่วง");
    }

    #[test]
    fn user_message_uses_internal_ids() {
        let m = user_message(&[("r1".into(), "หัวข้อ: \"เน็ตหลุด\"".into())]);
        assert_eq!(m, r#"{"tickets":[{"id":"r1","text":"หัวข้อ: \"เน็ตหลุด\""}]}"#);
    }
}
