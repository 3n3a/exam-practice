//! The rules of `schema/questions.schema.json`, plus the cross-field ones JSON Schema can't express.

use std::collections::HashSet;

use serde_json::{Map, Value};

/// Returns every problem found; an empty list means the set is valid.
pub fn validate(set: &Value) -> Vec<String> {
    let mut e = Vec::new();
    let Some(root) = object(
        set,
        "root",
        &["$schema", "exam", "domains", "questions"],
        &mut e,
    ) else {
        return e;
    };

    const EXAM: &[&str] = &[
        "code",
        "title",
        "blueprintVersion",
        "durationMinutes",
        "questionCount",
        "passPercent",
        "disclaimer",
    ];
    match root.get("exam") {
        Some(exam) => {
            if let Some(exam) = object(exam, "exam", EXAM, &mut e) {
                text(exam, "title", "exam", &mut e);
                for key in ["durationMinutes", "questionCount"] {
                    if exam
                        .get(key)
                        .is_some_and(|v| v.as_u64().is_none_or(|n| n == 0))
                    {
                        e.push(format!("exam: \"{key}\" must be a positive integer"));
                    }
                }
                let pass = exam.get("passPercent");
                if pass.is_some_and(|v| v.as_f64().is_none_or(|n| !(0.0..=100.0).contains(&n))) {
                    e.push("exam: \"passPercent\" must be between 0 and 100".into());
                }
            }
        }
        None => e.push("root: missing \"exam\"".into()),
    }

    let mut domains = HashSet::new();
    for (i, d) in list(root, "domains", "root", &mut e).iter().enumerate() {
        let at = format!("domains[{i}]");
        let Some(d) = object(d, &at, &["id", "name", "weight", "subtopics"], &mut e) else {
            continue;
        };
        text(d, "name", &at, &mut e);
        match d.get("id").and_then(domain_id) {
            Some(id) if !domains.insert(id.clone()) => e.push(format!("{at}: duplicate id")),
            Some(_) => {}
            None => e.push(format!(
                "{at}: \"id\" must be an integer or a non-empty string"
            )),
        }
        let weight = d.get("weight");
        if weight.is_some_and(|v| v.as_f64().is_none_or(|n| !(0.0..=100.0).contains(&n))) {
            e.push(format!("{at}: \"weight\" must be between 0 and 100"));
        }
    }

    let mut ids = HashSet::new();
    for (i, q) in list(root, "questions", "root", &mut e).iter().enumerate() {
        let name = q.get("id").and_then(Value::as_str).unwrap_or("no id");
        let at = format!("questions[{i}] ({name})");
        question(q, &at, &domains, &mut e);
        if let Some(id) = q.get("id").and_then(Value::as_str)
            && !ids.insert(id)
        {
            e.push(format!("{at}: duplicate id"));
        }
    }
    e
}

fn question(q: &Value, at: &str, domains: &HashSet<String>, e: &mut Vec<String>) {
    const KEYS: &[&str] = &[
        "id",
        "domain",
        "subtopic",
        "type",
        "question",
        "code",
        "options",
        "correct",
        "selectCount",
        "difficulty",
        "explanation",
        "reference",
    ];
    let Some(q) = object(q, at, KEYS, e) else {
        return;
    };
    text(q, "id", at, e);
    text(q, "question", at, e);
    if !q.get("explanation").is_some_and(Value::is_string) {
        e.push(format!("{at}: missing \"explanation\""));
    }
    if !q
        .get("domain")
        .and_then(domain_id)
        .is_some_and(|d| domains.contains(&d))
    {
        e.push(format!("{at}: unknown domain"));
    }
    if let Some(code) = q.get("code")
        && let Some(code) = object(code, &format!("{at}.code"), &["language", "source"], e)
    {
        text(code, "source", &format!("{at}.code"), e);
    }
    if let Some(r) = q.get("reference")
        && let Some(r) = object(r, &format!("{at}.reference"), &["topic", "url"], e)
    {
        text(r, "topic", &format!("{at}.reference"), e);
    }

    let options = list(q, "options", at, e);
    let mut option_ids = HashSet::new();
    for (i, o) in options.iter().enumerate() {
        let at = format!("{at}.options[{i}]");
        let Some(o) = object(o, &at, &["id", "text", "code"], e) else {
            continue;
        };
        text(o, "text", &at, e);
        if o.get("code").is_some_and(|c| !c.is_string()) {
            e.push(format!("{at}: \"code\" must be a string"));
        }
        match o.get("id").and_then(Value::as_str) {
            Some(id) if id.len() == 1 && id.as_bytes()[0].is_ascii_uppercase() => {
                if !option_ids.insert(id) {
                    e.push(format!("{at}: duplicate option id"));
                }
            }
            _ => e.push(format!("{at}: \"id\" must be one letter A-Z")),
        }
    }

    let correct = list(q, "correct", at, e);
    let mut seen = HashSet::new();
    for c in correct {
        match c.as_str() {
            Some(c) if !option_ids.contains(c) => {
                e.push(format!("{at}: correct answer \"{c}\" is not an option id"));
            }
            Some(c) if !seen.insert(c) => e.push(format!("{at}: \"correct\" repeats \"{c}\"")),
            Some(_) => {}
            None => e.push(format!("{at}: \"correct\" entries must be strings")),
        }
    }

    match q.get("type").and_then(Value::as_str) {
        Some("single") => {
            if options.len() < 2 {
                e.push(format!("{at}: needs at least 2 options"));
            }
            if correct.len() != 1 {
                e.push(format!(
                    "{at}: single-answer questions need exactly 1 correct answer"
                ));
            }
            if q.contains_key("selectCount") {
                e.push(format!("{at}: \"selectCount\" is only for multiple-select"));
            }
        }
        Some("multiple") => {
            if options.len() < 4 {
                e.push(format!(
                    "{at}: multiple-select questions need at least 4 options"
                ));
            }
            if correct.len() < 2 {
                e.push(format!(
                    "{at}: multiple-select questions need at least 2 correct answers"
                ));
            }
            if q.get("selectCount").and_then(Value::as_u64) != Some(correct.len() as u64) {
                e.push(format!(
                    "{at}: selectCount must equal the number of correct answers"
                ));
            }
        }
        _ => e.push(format!("{at}: type must be \"single\" or \"multiple\"")),
    }
}

/// Integer and string ids compare as text, like the player does.
fn domain_id(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn object<'a>(
    v: &'a Value,
    at: &str,
    keys: &[&str],
    e: &mut Vec<String>,
) -> Option<&'a Map<String, Value>> {
    let Some(map) = v.as_object() else {
        e.push(format!("{at}: must be an object"));
        return None;
    };
    for key in map.keys().filter(|k| !keys.contains(&k.as_str())) {
        e.push(format!("{at}: unknown field \"{key}\""));
    }
    Some(map)
}

fn text(map: &Map<String, Value>, key: &str, at: &str, e: &mut Vec<String>) {
    if map
        .get(key)
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        e.push(format!("{at}: \"{key}\" must be a non-empty string"));
    }
}

fn list<'a>(map: &'a Map<String, Value>, key: &str, at: &str, e: &mut Vec<String>) -> &'a [Value] {
    match map.get(key).and_then(Value::as_array) {
        Some(a) if !a.is_empty() => a,
        _ => {
            e.push(format!("{at}: \"{key}\" must be a non-empty array"));
            &[]
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn good() -> Value {
        json!({
            "exam": { "title": "T" },
            "domains": [{ "id": "own", "name": "Ownership" }],
            "questions": [{
                "id": "q1", "domain": "own", "type": "single", "question": "?",
                "code": { "language": "rust", "source": "let a = 1;" },
                "options": [{ "id": "A", "text": "yes" }, { "id": "B", "text": "no", "code": "x" }],
                "correct": ["A"], "explanation": "because"
            }]
        })
    }

    fn broken(change: impl FnOnce(&mut Value)) -> String {
        let mut set = good();
        change(&mut set);
        validate(&set).join("\n")
    }

    #[test]
    fn accepts_a_good_set_with_code() {
        assert_eq!(validate(&good()), Vec::<String>::new());
    }

    #[test]
    fn accepts_the_bundled_set() {
        let set = serde_json::from_str(include_str!("../sets/rust-basics.json")).unwrap();
        assert_eq!(validate(&set), Vec::<String>::new());
    }

    #[test]
    fn rejects_duplicate_question_id() {
        let errors = broken(|s| {
            let q = s["questions"][0].clone();
            s["questions"].as_array_mut().unwrap().push(q);
        });
        assert!(errors.contains("duplicate id"), "{errors}");
    }

    #[test]
    fn rejects_wrong_select_count() {
        let errors = broken(|s| {
            s["questions"][0]["type"] = json!("multiple");
            s["questions"][0]["selectCount"] = json!(3);
        });
        assert!(errors.contains("selectCount must equal"), "{errors}");
    }

    #[test]
    fn rejects_unknown_domain_and_field() {
        let errors = broken(|s| {
            s["questions"][0]["domain"] = json!("nope");
            s["questions"][0]["explaination"] = json!("typo");
        });
        assert!(errors.contains("unknown domain"), "{errors}");
        assert!(
            errors.contains("unknown field \"explaination\""),
            "{errors}"
        );
    }
}
