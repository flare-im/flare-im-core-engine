//! Error reason tables of a spec pack: a model group's `errors: {description, values: {CODE: meaning}}`
//! becomes one typed enum per platform, named `<Group>ErrorReason`, whose cases carry the server
//! code. Apps match `machineReason` with `of(...)` instead of comparing strings.

use anyhow::{Context, Result, bail};
use serde_json::Value;

pub(super) struct ErrorTable {
    pub(super) name: String,
    pub(super) description: Option<String>,
    /// (code, meaning), in code order.
    pub(super) values: Vec<(String, String)>,
}

/// Reads the `errors` table of one model group file, if it has one.
pub(super) fn table(rel: &str, group: &Value) -> Result<Option<ErrorTable>> {
    let Some(errors) = group.get("errors") else {
        return Ok(None);
    };
    let group_name = group
        .get("group")
        .and_then(Value::as_str)
        .with_context(|| format!("{rel}: an errors table needs the file's group name"))?;
    let values = errors
        .get("values")
        .and_then(Value::as_object)
        .with_context(|| format!("{rel}: errors.values must be an object of code: meaning"))?;
    if values.is_empty() {
        bail!("{rel}: errors.values is empty");
    }
    let mut out = Vec::new();
    for (code, meaning) in values {
        let valid = code.starts_with(|c: char| c.is_ascii_uppercase())
            && code
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            bail!("{rel}: error code {code:?} must be UPPER_SNAKE_CASE");
        }
        let meaning = meaning
            .as_str()
            .with_context(|| format!("{rel}: errors.values.{code} must be a string"))?;
        out.push((code.clone(), meaning.to_owned()));
    }
    out.sort();
    Ok(Some(ErrorTable {
        name: format!(
            "{}ErrorReason",
            upper_camel(&group_name.to_ascii_uppercase())
        ),
        description: errors
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
        values: out,
    }))
}

/// `ACME_ORDER_NOT_FOUND` -> `acmeOrderNotFound`.
fn lower_camel(code: &str) -> String {
    let mut out = String::new();
    for (index, part) in code.split('_').filter(|p| !p.is_empty()).enumerate() {
        let lower = part.to_ascii_lowercase();
        if index == 0 {
            out.push_str(&lower);
        } else {
            let mut chars = lower.chars();
            if let Some(first) = chars.next() {
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    out
}

fn upper_camel(code: &str) -> String {
    let lower = lower_camel(code);
    let mut chars = lower.chars();
    chars
        .next()
        .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

fn comment(l: &mut Vec<String>, indent: &str, marker: &str, text: Option<&str>) {
    if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
        for line in text.lines() {
            l.push(format!("{indent}{marker} {}", line.trim_end()));
        }
    }
}

pub(super) fn dart(tables: &[ErrorTable]) -> Vec<String> {
    let mut l = Vec::new();
    for t in tables {
        l.push(String::new());
        comment(&mut l, "", "///", t.description.as_deref());
        l.push(format!("enum {} {{", t.name));
        for (index, (code, meaning)) in t.values.iter().enumerate() {
            let end = if index + 1 == t.values.len() {
                ';'
            } else {
                ','
            };
            comment(&mut l, "  ", "///", Some(meaning));
            l.push(format!("  {}('{code}'){end}", lower_camel(code)));
        }
        l.push(String::new());
        l.push(format!("  const {}(this.code);", t.name));
        l.push(String::new());
        l.push("  /// The server code (`machineReason`).".into());
        l.push("  final String code;".into());
        l.push(String::new());
        l.push("  /// The reason for a `machineReason`; null for any other code.".into());
        l.push(format!("  static {}? of(String? machineReason) {{", t.name));
        l.push("    for (final value in values) {".into());
        l.push("      if (value.code == machineReason) return value;".into());
        l.push("    }".into());
        l.push("    return null;".into());
        l.push("  }".into());
        l.push("}".into());
    }
    l
}

pub(super) fn kotlin(tables: &[ErrorTable]) -> Vec<String> {
    let mut l = Vec::new();
    for t in tables {
        l.push(String::new());
        comment(&mut l, "", "//", t.description.as_deref());
        l.push(format!("enum class {}(val code: String) {{", t.name));
        for (code, meaning) in &t.values {
            comment(&mut l, "    ", "//", Some(meaning));
            l.push(format!("    {code}(\"{code}\"),"));
        }
        l.push("    ;".into());
        l.push(String::new());
        l.push("    companion object {".into());
        l.push("        /** The reason for a `machineReason`; null for any other code. */".into());
        l.push(format!(
            "        fun of(machineReason: String?): {}? = values().firstOrNull {{ it.code == machineReason }}",
            t.name
        ));
        l.push("    }".into());
        l.push("}".into());
    }
    l
}

pub(super) fn swift(tables: &[ErrorTable]) -> Vec<String> {
    let mut l = Vec::new();
    for t in tables {
        l.push(String::new());
        comment(&mut l, "", "///", t.description.as_deref());
        l.push(format!(
            "public enum {}: String, CaseIterable, Sendable {{",
            t.name
        ));
        for (code, meaning) in &t.values {
            comment(&mut l, "    ", "///", Some(meaning));
            l.push(format!("    case {} = \"{code}\"", lower_camel(code)));
        }
        l.push(String::new());
        l.push("    /// The reason for a `machineReason`; nil for any other code.".into());
        l.push("    public init?(machineReason: String?) {".into());
        l.push("        guard let machineReason else { return nil }".into());
        l.push("        self.init(rawValue: machineReason)".into());
        l.push("    }".into());
        l.push("}".into());
    }
    l
}

pub(super) fn typescript(tables: &[ErrorTable]) -> Vec<String> {
    let mut l = Vec::new();
    for t in tables {
        l.push(String::new());
        comment(&mut l, "", "//", t.description.as_deref());
        l.push(format!("export enum {} {{", t.name));
        for (code, meaning) in &t.values {
            comment(&mut l, "  ", "//", Some(meaning));
            l.push(format!("  {} = '{code}',", upper_camel(code)));
        }
        l.push("}".into());
        l.push(String::new());
        l.push("// The reason for a `machineReason`; undefined for any other code.".into());
        let mut chars = t.name.chars();
        let fn_name = chars
            .next()
            .map(|c| c.to_ascii_lowercase().to_string() + chars.as_str())
            .unwrap_or_default();
        l.push(format!(
            "export function {fn_name}Of(machineReason: string | null | undefined): {} | undefined {{",
            t.name
        ));
        l.push(format!(
            "  return (Object.values({0}) as string[]).includes(machineReason ?? '') ? machineReason as {0} : undefined;",
            t.name
        ));
        l.push("}".into());
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_group_table_and_names_cases() {
        let group = json!({"group": "order", "errors": {"description": "d", "values": {
            "ACME_ORDER_NOT_FOUND": "a", "ACME_ORDER_CLOSED": "b"}}});
        let t = table("order.json", &group).unwrap().unwrap();
        assert_eq!(t.name, "OrderErrorReason");
        assert_eq!(t.values[0].0, "ACME_ORDER_CLOSED");
        assert_eq!(lower_camel("ACME_ORDER_NOT_FOUND"), "acmeOrderNotFound");
        assert_eq!(upper_camel("ACME_ORDER_CLOSED"), "AcmeOrderClosed");
        assert!(
            swift(&[t])
                .iter()
                .any(|l| l.contains("case acmeOrderClosed = \"ACME_ORDER_CLOSED\""))
        );
        let bad = json!({"group": "order", "errors": {"values": {"acme_order": "x"}}});
        assert!(table("order.json", &bad).is_err());
        assert!(table("x.json", &json!({"group": "x"})).unwrap().is_none());
    }
}
