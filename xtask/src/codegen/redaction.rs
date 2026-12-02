//! Text output of generated models that hold secrets (`"sensitive": true` on a spec field:
//! proofs, tokens, credentials). Kotlin data classes and Swift structs print every field by
//! default; these replace that output so a secret shows as `<redacted>`. Dart classes and TS
//! objects print no fields of their own, so they need nothing.

use super::swift_identifier;

/// `(field name, sensitive)` in declaration order.
pub(crate) type Fields<'a> = [(&'a str, bool)];

/// The `toString` override of a Kotlin data class, or None when no field is sensitive.
pub(crate) fn kotlin_to_string(model: &str, fields: &Fields) -> Option<String> {
    if !fields.iter().any(|(_, sensitive)| *sensitive) {
        return None;
    }
    let parts = fields
        .iter()
        .map(|(name, sensitive)| {
            if *sensitive {
                format!("{name}=<redacted>")
            } else {
                format!("{name}=${{{name}}}")
            }
        })
        .collect::<Vec<_>>();
    Some(format!(
        "    override fun toString(): String = \"{model}({})\"",
        parts.join(", ")
    ))
}

/// An extension giving a Swift struct `description`, `debugDescription` and the mirror `dump`
/// walks, or None when no field is sensitive.
pub(crate) fn swift_extension(model: &str, fields: &Fields) -> Option<Vec<String>> {
    if !fields.iter().any(|(_, sensitive)| *sensitive) {
        return None;
    }
    let shown = |name: &str, sensitive: bool| {
        if sensitive {
            "\"<redacted>\"".to_owned()
        } else {
            format!("String(describing: self.{})", swift_identifier(name))
        }
    };
    let parts = fields
        .iter()
        .map(|(name, sensitive)| format!("{name}: \\({})", shown(name, *sensitive)))
        .collect::<Vec<_>>();
    let children = fields
        .iter()
        .map(|(name, sensitive)| format!("\"{name}\": {}", shown(name, *sensitive)))
        .collect::<Vec<_>>();
    Some(vec![
        format!(
            "extension {model}: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {{"
        ),
        format!(
            "    public var description: String {{ \"{model}({})\" }}",
            parts.join(", ")
        ),
        "    public var debugDescription: String { description }".to_owned(),
        format!(
            "    public var customMirror: Mirror {{ Mirror(self, children: [{}], displayStyle: .struct) }}",
            children.join(", ")
        ),
        "}".to_owned(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_fields_are_redacted() {
        let fields = [("proof", true), ("kid", false)];
        assert_eq!(
            kotlin_to_string("Proof", &fields).unwrap(),
            "    override fun toString(): String = \"Proof(proof=<redacted>, kid=${kid})\""
        );
        let swift = swift_extension("Proof", &fields).unwrap().join("\n");
        assert!(
            swift
                .contains(r#"Proof(proof: \("<redacted>"), kid: \(String(describing: self.kid)))"#)
        );
        assert!(!swift.contains("self.proof"));
        assert!(kotlin_to_string("Plain", &[("kid", false)]).is_none());
        assert!(swift_extension("Plain", &[("kid", false)]).is_none());
    }
}
