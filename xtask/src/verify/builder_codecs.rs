//! The Swift and Kotlin message builders send each request through a hand-written `<model>ToMap`
//! in the adapter templates (TypeScript and Dart generate theirs from the spec). A field the spec
//! adds and such a codec forgets never reaches the core, so codegen-check fails on it.

use anyhow::Result;
use std::path::Path;

use crate::codegen::APPLE_WIRE_CODEC;
use crate::{
    child_arr, emit_errors, fail, load_expanded_client_spec, lower_first,
    message_builder_request_models, str_field,
};

const KOTLIN_WIRE_CODEC: &str = include_str!("../../templates/android-adapter/codec/WireCodec.kt");

pub(crate) fn verify_builder_request_codecs(root: &Path) -> Result<()> {
    let spec = load_expanded_client_spec(root)?;
    let mut errors = Vec::new();
    for (name, model) in message_builder_request_models(&spec) {
        let codec = format!("{}ToMap", lower_first(&name));
        let codecs = [
            ("Swift", APPLE_WIRE_CODEC, format!("func {codec}(")),
            ("Kotlin", KOTLIN_WIRE_CODEC, format!("fun {codec}(")),
        ];
        for (language, source, opener) in codecs {
            let Some(body) = function_body(source, &opener) else {
                fail(&mut errors, format!("{language} has no {codec}"));
                continue;
            };
            for field in child_arr(model, "fields") {
                let wire = match str_field(field, "wireName") {
                    "" => str_field(field, "name"),
                    wire => wire,
                };
                if !body.contains(&format!("\"{wire}\"")) {
                    fail(
                        &mut errors,
                        format!("{language} {codec} does not send {wire}"),
                    );
                }
            }
        }
    }
    emit_errors("builder-request-codecs", errors)
}

/// The top-level function `opener` starts, up to its closing brace at the start of a line.
fn function_body<'a>(source: &'a str, opener: &str) -> Option<&'a str> {
    let rest = &source[source.find(opener)? + opener.len()..];
    Some(rest.find("\n}").map_or(rest, |end| &rest[..end]))
}

#[cfg(test)]
mod tests {
    use super::function_body;

    #[test]
    fn a_function_body_ends_at_its_closing_brace() {
        let source = "fun aToMap(r: A) = buildMap {\n    put(\"x\", r.x)\n}\n\nfun bToMap(r: B) = buildMap {\n    put(\"y\", r.y)\n}\n";
        let body = function_body(source, "fun aToMap(").unwrap();
        assert!(body.contains("\"x\""));
        assert!(!body.contains("\"y\""));
        assert!(function_body(source, "fun cToMap(").is_none());
    }
}
