//! What a column probably means (US-5.3): identifier, date, measure (with
//! its unit), category, contact detail, free text. Rule-based and
//! deterministic, from the column's name, type, statistics and the share of
//! text values that match a pattern. Evidence never contains a value.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Text values examined per column for patterns (the first ones seen).
pub const PATTERN_SAMPLE: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Identifier,
    Date,
    Measure,
    Category,
    Flag,
    Contact,
    Text,
    Other,
}

impl Role {
    pub const ALL: &[&str] = &[
        "identifier",
        "date",
        "measure",
        "category",
        "flag",
        "contact",
        "text",
        "other",
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Semantic {
    pub role: Role,
    /// Canonical unit (`kg`, `%`, `years`, `USD`, …) when one was found.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub unit: Option<String>,
    /// 0–1, two decimals.
    pub confidence: f64,
    /// Why, in words; never contains values.
    pub evidence: Vec<String>,
}

/// Pattern counts over the first `PATTERN_SAMPLE` non-blank text values.
#[derive(Debug, Clone, Default)]
pub struct TextPatterns {
    pub checked: u64,
    pub date: u64,
    /// Values that parse as a day-first date and as a month-first date.
    pub date_ambiguous: u64,
    pub email: u64,
    /// Number followed by a known unit, by canonical unit.
    pub units: HashMap<&'static str, u64>,
}

impl TextPatterns {
    pub fn observe(&mut self, v: &str) {
        let v = v.trim();
        if v.is_empty() || self.checked >= PATTERN_SAMPLE {
            return;
        }
        self.checked += 1;
        if let Some(ambiguous) = date_like(v) {
            self.date += 1;
            if ambiguous {
                self.date_ambiguous += 1;
            }
        } else if email_like(v) {
            self.email += 1;
        } else if let Some(u) = number_with_unit(v) {
            *self.units.entry(u).or_default() += 1;
        }
    }
}

/// What the detector needs to know about one column.
pub struct Input<'a> {
    pub name: &'a str,
    pub data_type: &'a str,
    pub kind: crate::profile::Kind,
    pub count: u64,
    pub distinct: u64,
    pub unique_ratio: f64,
    pub likely_identifier: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean_length: Option<f64>,
    pub is_category: bool,
    pub patterns: Option<&'a TextPatterns>,
}

fn round2(x: f64) -> f64 {
    (x.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

fn pct(x: f64) -> String {
    format!("{}%", (x * 100.0).round() as i64)
}

/// Lower-case name tokens: `HeightCm`, `height_cm`, `height (cm)` → [height, cm].
pub fn tokens(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c.is_alphanumeric() || c == '%' {
            if c.is_uppercase() && prev_lower && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
            cur.extend(c.to_lowercase());
        } else {
            prev_lower = false;
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Canonical unit for a name token or a value suffix.
fn unit_of(token: &str) -> Option<&'static str> {
    Some(match token {
        "kg" | "kgs" | "kilograms" => "kg",
        "g" | "grams" => "g",
        "mg" => "mg",
        "lb" | "lbs" | "pounds" => "lb",
        "cm" => "cm",
        "mm" => "mm",
        "km" => "km",
        "inch" | "inches" => "in",
        "ft" | "feet" => "ft",
        "ml" => "ml",
        "usd" | "dollars" => "USD",
        "eur" | "euro" | "euros" => "EUR",
        "gbp" => "GBP",
        "inr" | "rupees" => "INR",
        "%" | "pct" | "percent" | "percentage" => "%",
        "years" | "yrs" => "years",
        "months" => "months",
        "weeks" => "weeks",
        "days" => "days",
        "hours" | "hrs" => "hours",
        "minutes" | "mins" => "minutes",
        "seconds" | "secs" | "sec" => "seconds",
        "ms" => "ms",
        "bpm" => "bpm",
        "mmhg" => "mmHg",
        "celsius" | "degc" | "°c" => "°C",
        "fahrenheit" | "degf" | "°f" => "°F",
        "kcal" => "kcal",
        "mmol" => "mmol/L",
        _ => return None,
    })
}

const ID_TOKENS: &[&str] = &["id", "uuid", "guid", "key", "code", "identifier"];

/// `Some(ambiguous)` when `v` looks like a date; ambiguous when it reads as
/// both day-first and month-first.
fn date_like(v: &str) -> Option<bool> {
    let d = if v.len() > 10 && matches!(v.as_bytes().get(10), Some(b'T' | b' ')) {
        &v[..10]
    } else {
        v
    };
    if d.len() < 8 || d.len() > 10 {
        return None;
    }
    let ok = |f: &str| NaiveDate::parse_from_str(d, f).is_ok();
    if ["%Y-%m-%d", "%Y/%m/%d"].iter().any(|f| ok(f)) {
        return Some(false);
    }
    let dmy = ["%d/%m/%Y", "%d.%m.%Y", "%d-%m-%Y"].iter().any(|f| ok(f));
    let mdy = ["%m/%d/%Y", "%m-%d-%Y"].iter().any(|f| ok(f));
    match (dmy, mdy) {
        (true, true) => Some(true),
        (true, false) | (false, true) => Some(false),
        _ => None,
    }
}

fn email_like(v: &str) -> bool {
    let Some((local, domain)) = v.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !v.contains(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
}

fn number_with_unit(v: &str) -> Option<&'static str> {
    let split = v
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+')))
        .map(|(i, _)| i)?;
    let (num, rest) = v.split_at(split);
    if num.is_empty() || num.replace(',', "").parse::<f64>().is_err() {
        return None;
    }
    unit_of(&rest.trim().to_lowercase())
}

fn is_integer_type(dt: &str) -> bool {
    dt.starts_with("Int") || dt.starts_with("UInt")
}

pub fn infer(c: &Input) -> Semantic {
    use crate::profile::Kind;
    let toks = tokens(c.name);
    let has = |t: &str| toks.iter().any(|x| x == t);
    let name_unit = toks.iter().rev().find_map(|t| unit_of(t));
    let name_id = toks.last().is_some_and(|t| ID_TOKENS.contains(&t.as_str()))
        || toks.iter().any(|t| t == "uuid" || t == "guid");
    let mut ev = Vec::new();
    let out = |role, unit: Option<&str>, conf: f64, ev: Vec<String>| Semantic {
        role,
        unit: unit.map(str::to_string),
        confidence: round2(conf),
        evidence: ev,
    };

    // Text patterns first: they say most about text columns.
    if let Some(p) = c.patterns.filter(|p| p.checked >= 5) {
        let share = |n: u64| n as f64 / p.checked as f64;
        if share(p.email) >= 0.8 {
            ev.push(format!(
                "{} of values look like email addresses",
                pct(share(p.email))
            ));
            ev.push("contact details are personal data".into());
            return out(Role::Contact, None, 0.6 + 0.35 * share(p.email), ev);
        }
        if share(p.date) >= 0.9 {
            ev.push(format!("{} of values look like dates", pct(share(p.date))));
            if share(p.date_ambiguous) >= 0.5 {
                ev.push("day and month order is ambiguous; check the source".into());
            }
            ev.push("stored as text, so convert it before date arithmetic".into());
            return out(Role::Date, None, 0.5 + 0.4 * share(p.date), ev);
        }
        if let Some((u, n)) = p
            .units
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            && share(*n) >= 0.9
        {
            ev.push(format!(
                "{} of values are a number with the unit {u}",
                pct(share(*n))
            ));
            ev.push("stored as text, so convert it before calculating".into());
            return out(Role::Measure, Some(u), 0.5 + 0.35 * share(*n), ev);
        }
    }

    if c.kind == Kind::Temporal {
        ev.push(format!("stored as a date or time ({})", c.data_type));
        return out(Role::Date, None, 0.99, ev);
    }
    if c.kind == Kind::Boolean {
        ev.push("stored as true or false".into());
        return out(Role::Flag, None, 0.95, ev);
    }

    // Years stored as numbers.
    if c.kind == Kind::Numeric
        && is_integer_type(c.data_type)
        && (has("year") || has("yr"))
        && c.min.is_some_and(|m| m >= 1800.0)
        && c.max.is_some_and(|m| m <= 2200.0)
    {
        ev.push("the name says year and every value is between 1800 and 2200".into());
        return out(Role::Date, Some("year"), 0.85, ev);
    }

    let id_type = (c.kind == Kind::Numeric && is_integer_type(c.data_type)) || c.kind == Kind::Text;
    if id_type && (name_id || c.likely_identifier) {
        let mut conf: f64 = 0.4;
        if name_id {
            ev.push("the name says it is an identifier".into());
            conf += 0.3;
        }
        if c.likely_identifier {
            ev.push(format!("{} of values are unique", pct(c.unique_ratio)));
            conf += 0.25;
        } else {
            ev.push(format!(
                "values repeat ({} unique), so it may refer to rows of another table",
                pct(c.unique_ratio)
            ));
        }
        return out(Role::Identifier, None, conf, ev);
    }

    if c.kind == Kind::Numeric {
        let mut conf: f64 = 0.6;
        let mut unit = name_unit;
        if let Some(u) = unit {
            ev.push(format!("the name gives the unit {u}"));
            conf += 0.25;
            if u == "%" && c.max.is_some_and(|m| m > 100.0) {
                ev.push("but some values are above 100".into());
                conf -= 0.3;
            }
        } else if has("age") && c.min.is_some_and(|m| m >= 0.0) && c.max.is_some_and(|m| m <= 130.0)
        {
            unit = Some("years");
            ev.push("an age between 0 and 130 is usually in years".into());
            conf += 0.1;
        } else {
            ev.push("a number with no unit in its name".into());
        }
        if c.is_category {
            ev.push(format!(
                "only {} distinct values, so it may be a coded category",
                c.distinct
            ));
            conf -= 0.15;
        }
        return out(Role::Measure, unit, conf, ev);
    }

    if c.kind == Kind::Text {
        if c.is_category {
            ev.push(format!(
                "{} distinct values across {} rows",
                c.distinct, c.count
            ));
            return out(Role::Category, None, 0.85, ev);
        }
        if c.mean_length.is_some_and(|l| l >= 30.0) {
            ev.push("long values with many distinct entries".into());
            return out(Role::Text, None, 0.75, ev);
        }
        ev.push("short text with many distinct values".into());
        return out(Role::Text, None, 0.5, ev);
    }
    ev.push(format!("type {} has no specific meaning", c.data_type));
    out(Role::Other, None, 0.3, ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Kind;

    fn input<'a>(name: &'a str, dt: &'a str, kind: Kind) -> Input<'a> {
        Input {
            name,
            data_type: dt,
            kind,
            count: 100,
            distinct: 80,
            unique_ratio: 0.8,
            likely_identifier: false,
            min: None,
            max: None,
            mean_length: None,
            is_category: false,
            patterns: None,
        }
    }

    fn patterns(values: &[&str]) -> TextPatterns {
        let mut p = TextPatterns::default();
        for v in values {
            p.observe(v);
        }
        p
    }

    #[test]
    fn tokens_split_snake_camel_and_brackets() {
        assert_eq!(tokens("height_cm"), ["height", "cm"]);
        assert_eq!(tokens("HeightCm"), ["height", "cm"]);
        assert_eq!(tokens("Weight (kg)"), ["weight", "kg"]);
        assert_eq!(tokens("studentID"), ["student", "id"]);
    }

    #[test]
    fn identifiers_by_name_and_by_uniqueness() {
        let mut c = input("student_id", "Int64", Kind::Numeric);
        c.likely_identifier = true;
        c.unique_ratio = 1.0;
        let s = infer(&c);
        assert_eq!((s.role, s.confidence), (Role::Identifier, 0.95));
        // A repeating id is still an identifier: a reference to another table.
        let mut c = input("school_id", "Int64", Kind::Numeric);
        c.unique_ratio = 0.1;
        let s = infer(&c);
        assert_eq!(s.role, Role::Identifier);
        assert!(
            s.evidence.iter().any(|e| e.contains("another table")),
            "{s:?}"
        );
        // A float that happens to be unique is a measure, not an id.
        let mut c = input("score", "Float64", Kind::Numeric);
        c.likely_identifier = true;
        assert_eq!(infer(&c).role, Role::Measure);
    }

    #[test]
    fn units_from_names_and_values() {
        let s = infer(&input("weight_kg", "Float64", Kind::Numeric));
        assert_eq!((s.role, s.unit.as_deref()), (Role::Measure, Some("kg")));
        let mut c = input("attendance_pct", "Float64", Kind::Numeric);
        c.max = Some(250.0);
        let s = infer(&c);
        assert_eq!(s.unit.as_deref(), Some("%"));
        assert!(s.confidence < 0.7 && s.evidence.iter().any(|e| e.contains("above 100")));
        let mut c = input("age", "Int64", Kind::Numeric);
        (c.min, c.max) = (Some(5.0), Some(19.0));
        assert_eq!(infer(&c).unit.as_deref(), Some("years"));
        let p = patterns(&["12 kg", "13.5kg", "11 KG", "14 kg", "10 kg"]);
        let mut c = input("weight", "Utf8", Kind::Text);
        c.patterns = Some(&p);
        let s = infer(&c);
        assert_eq!((s.role, s.unit.as_deref()), (Role::Measure, Some("kg")));
    }

    #[test]
    fn dates_years_contacts_and_categories() {
        let s = infer(&input("visit", "Date32", Kind::Temporal));
        assert_eq!(s.role, Role::Date);
        let p = patterns(&[
            "2024-01-05",
            "2024-02-11",
            "2024-03-01T10:00:00",
            "2023-12-31",
            "2024-06-30",
        ]);
        let mut c = input("visit", "Utf8", Kind::Text);
        c.patterns = Some(&p);
        assert_eq!(infer(&c).role, Role::Date);
        let p = patterns(&[
            "01/02/2024",
            "03/04/2024",
            "05/06/2024",
            "07/08/2024",
            "09/10/2024",
        ]);
        c.patterns = Some(&p);
        assert!(infer(&c).evidence.iter().any(|e| e.contains("ambiguous")));
        let mut c = input("enrol_year", "Int64", Kind::Numeric);
        (c.min, c.max) = (Some(2001.0), Some(2024.0));
        assert_eq!(infer(&c).unit.as_deref(), Some("year"));
        let p = patterns(&["a@x.org", "b@y.edu", "c@z.com", "d@x.org", "e@y.org"]);
        let mut c = input("contact", "Utf8", Kind::Text);
        c.patterns = Some(&p);
        let s = infer(&c);
        assert_eq!(s.role, Role::Contact);
        assert!(
            !s.evidence.join(" ").contains('@'),
            "evidence never has values"
        );
        let mut c = input("group", "Utf8", Kind::Text);
        c.is_category = true;
        assert_eq!(infer(&c).role, Role::Category);
        assert_eq!(
            infer(&input("passed", "Boolean", Kind::Boolean)).role,
            Role::Flag
        );
    }

    #[test]
    fn roles_match_what_the_api_accepts() {
        assert_eq!(Role::ALL, rdl_db::MEANING_ROLES);
        for r in Role::ALL {
            let parsed: Role = serde_json::from_value(serde_json::json!(r)).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), *r);
        }
    }

    #[test]
    fn pattern_sampling_is_bounded() {
        let mut p = TextPatterns::default();
        for _ in 0..(PATTERN_SAMPLE + 10) {
            p.observe("2024-01-01");
        }
        assert_eq!(p.checked, PATTERN_SAMPLE);
    }
}
