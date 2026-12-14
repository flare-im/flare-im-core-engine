//! An init without a data root can leak `last_session_user` through the real user directory.
use proc_macro2::{Delimiter, TokenStream, TokenTree, TokenTree::*};

pub(super) fn init_calls_without_data_root(source: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    if source.contains("init") {
        scan(
            source.parse().expect("tokenize Rust test source"),
            &mut lines,
        );
    }
    lines
}

// Token groups keep nested arguments, comments and string literals out of the
// enclosing block's bindings. Recurse into macros too, including async test helpers.
fn scan(stream: TokenStream, lines: &mut Vec<usize>) {
    let tokens: Vec<_> = stream.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        let Group(group) = token else { continue };
        if group.delimiter() == Delimiter::Parenthesis
            && let [scope @ .., Punct(dot), Ident(method)] = &tokens[..index]
            && dot.as_char() == '.'
            && method == "init"
            && !has_data_root(scope, group.stream())
        {
            lines.push(dot.span().start().line);
        }
        scan(group.stream(), lines);
    }
}

fn comma(token: &TokenTree) -> bool {
    matches!(token, Punct(p) if p.as_char() == ',')
}

fn has_data_root(scope: &[TokenTree], args: TokenStream) -> bool {
    let args: Vec<_> = args.into_iter().collect();
    let Some([Ident(some), Group(value)]) = args.split(comma).nth(1) else {
        return false;
    };
    if some != "Some" {
        return false;
    }
    let mut value: Vec<_> = value.stream().into_iter().collect();
    if value.last().is_some_and(comma) {
        value.pop();
    }
    match value.as_slice() {
        [Ident(helper), Group(_)] if helper == "overlay" => true,
        [Ident(name)] => local(scope, name).is_some_and(|(_, rhs)| rooted_overlay(rhs)),
        _ => rooted_overlay(&value) || rooted_json(scope, &value),
    }
}

fn rooted_overlay(value: &[TokenTree]) -> bool {
    let [.., Ident(name), Group(fields)] = value else {
        return false;
    };
    if name != "SdkConfigOverlay" || fields.delimiter() != Delimiter::Brace {
        return false;
    }
    let fields: Vec<_> = fields.stream().into_iter().collect();
    fields.split(comma).any(|field| {
        matches!(field, [Ident(key), Punct(colon), Ident(some), Group(path)]
            if key == "data_url" && colon.as_char() == ':' && some == "Some"
                && has_path(&path.stream().into_iter().collect::<Vec<_>>()))
    })
}

fn has_path(path: &[TokenTree]) -> bool {
    match path {
        [] => false,
        [Ident(id)] if id == "null" || id == "None" => false,
        [.., Ident(constructor), Group(args)]
            if (constructor == "new" || constructor == "default") && args.stream().is_empty() =>
        {
            false
        }
        [Literal(s), ..] => serde_json::from_str::<String>(&s.to_string())
            .is_ok_and(|value| !value.trim().is_empty()),
        _ => true,
    }
}

fn json_call(value: &[TokenTree], operation: &str) -> Option<Vec<TokenTree>> {
    let [
        ..,
        Ident(method),
        Group(args),
        Punct(dot),
        Ident(unwrap),
        Group(empty),
    ] = value
    else {
        return None;
    };
    (method == operation && dot.as_char() == '.' && unwrap == "unwrap" && empty.stream().is_empty())
        .then(|| args.stream().into_iter().collect())
}

fn rooted_json_object(input: &[TokenTree]) -> bool {
    let [.., Ident(json), Punct(bang), Group(args)] = input else {
        return false;
    };
    let args: Vec<_> = args.stream().into_iter().collect();
    let [Group(object)] = args.as_slice() else {
        return false;
    };
    json == "json"
        && bang.as_char() == '!'
        && object.delimiter() == Delimiter::Brace
        && object
            .stream()
            .into_iter()
            .collect::<Vec<_>>()
            .split(comma)
            .any(|field| {
                matches!(field, [Literal(key), Punct(colon), path @ ..]
                if key.to_string() == "\"dataUrl\"" && colon.as_char() == ':' && has_path(path))
            })
}

// Follow only the immutable bindings used by this call, at the point each was
// read. A different config or a wire value from another block proves nothing.
fn rooted_json(scope: &[TokenTree], value: &[TokenTree]) -> bool {
    let Some(input) = json_call(value, "from_value") else {
        return false;
    };
    let [Ident(wire)] = input.as_slice() else {
        return rooted_json_object(&input);
    };
    let Some((before, rhs)) = local(scope, wire) else {
        return false;
    };
    let Some(serialized) = json_call(rhs, "to_value") else {
        return false;
    };
    matches!(serialized.as_slice(), [Punct(reference), Ident(config)]
        if reference.as_char() == '&' && local(before, config).is_some_and(|(_, rhs)| rooted_overlay(rhs)))
}

// Destructuring can hide an earlier binding even when the new value cannot be traced.
fn mentions(token: &TokenTree, name: &proc_macro2::Ident) -> bool {
    match token {
        Ident(id) => id == name,
        Group(group) => group.stream().into_iter().any(|t| mentions(&t, name)),
        _ => false,
    }
}

fn local<'a>(
    scope: &'a [TokenTree],
    name: &proc_macro2::Ident,
) -> Option<(&'a [TokenTree], &'a [TokenTree])> {
    for (index, token) in scope.iter().enumerate().rev() {
        if !matches!(token, Ident(keyword) if keyword == "let") {
            continue;
        }
        let declaration = &scope[index + 1..];
        let equals = declaration
            .iter()
            .position(|t| matches!(t, Punct(p) if p.as_char() == '='))?;
        let pattern = &declaration[..equals];
        if !pattern.iter().any(|t| mentions(t, name)) {
            continue;
        }
        if !matches!(pattern, [Ident(_)]) {
            return None;
        }
        let rhs = &declaration[equals + 1..];
        let end = rhs
            .iter()
            .position(|t| matches!(t, Punct(p) if p.as_char() == ';'))?;
        return Some((&scope[..index], &rhs[..end]));
    }
    None
}

#[test]
fn init_requires_a_top_level_nonempty_path_in_the_config_argument() {
    let source = r#"client.init(None, Some(serde_json::from_value(json!({"appId": "a", "dataUrl": root})).unwrap()));
client.init(None, Some(serde_json::from_value(json!({"dataUrl": null})).unwrap()));
client.init(None, Some(serde_json::from_value(json!({"other": {"dataUrl": root}})).unwrap()));
client.init(None, Some(SdkConfigOverlay { data_url: Some(" ".into()), ..Default::default() }));
client.init(Some("data_url".into()), None);
"#;
    assert_eq!(init_calls_without_data_root(source), vec![2, 3, 4, 5]);
}

#[test]
fn init_tracks_the_serialized_config_and_rejects_unrooted_or_shadowed_values() {
    let source = r#"let rooted = SdkConfigOverlay { data_url: Some(root.display().to_string()), ..Default::default() };
let other = SdkConfigOverlay { data_url: None, ..Default::default() };
let wire = serde_json::to_value(&rooted).unwrap();
client.init(None, Some(serde_json::from_value(wire).unwrap()));
let wire = serde_json::to_value(&other).unwrap();
client.init(None, Some(serde_json::from_value(wire).unwrap()));
client.init(None, Some(other));
client.init(None, None); // dataUrl
"#;
    assert_eq!(init_calls_without_data_root(source), vec![6, 7, 8]);
}

#[test]
fn init_rejects_a_replaced_wire_value_and_empty_serialized_roots() {
    let source = r#"let config = SdkConfigOverlay { data_url: Some(root.display().to_string()), ..Default::default() };
let wire = serde_json::to_value(&config).unwrap();
let (wire, _) = (serde_json::json!({}), wire);
client.init(None, Some(serde_json::from_value(wire).unwrap()));
let config = SdkConfigOverlay { data_url: Some(String::new()), ..Default::default() };
let wire = serde_json::to_value(&config).unwrap();
client.init(None, Some(serde_json::from_value(wire).unwrap()));
let config = SdkConfigOverlay { data_url: Some(Default::default()), ..Default::default() };
client.init(None, Some(config));
"#;
    assert_eq!(init_calls_without_data_root(source), vec![4, 7, 9]);
}
