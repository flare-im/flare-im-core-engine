use super::spec::parse_type;
use super::*;

#[test]
fn camel_lowers_all_caps_words() {
    assert_eq!(camel("CAMERA"), "camera");
    assert_eq!(camel("USER_CARD"), "userCard");
    assert_eq!(camel("item.changed"), "itemChanged");
    assert_eq!(camel("get_item"), "getItem");
    assert_eq!(camel("userCard"), "userCard");
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/extension-pack")
}

/// The fixture pack generates exactly the checked-in packages; `--check` passes on them and
/// names the file that drifted otherwise.
#[test]
fn fixture_pack_generates_the_expected_packages() {
    let files = generate(&fixture().join("spec")).unwrap();
    let expected = fixture().join("expected");
    assert_eq!(drift(&files, &expected), Vec::<String>::new());
    assert_eq!(files.len(), 8);
    let dart = &files["dart/lib/example_pack.dart"];
    assert!(dart.contains("Future<Item> getItem(GetItemRequest request) async =>"));
    assert!(dart.contains("operation: operation,"));
    assert!(files["typescript/src/index.ts"].contains("'example.items.get'"));

    let scratch = std::env::temp_dir().join(format!("extension-codegen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let args = |check: bool| {
        let mut args = vec![
            "--spec".to_string(),
            fixture().join("spec").display().to_string(),
            "--out".to_string(),
            scratch.display().to_string(),
        ];
        if check {
            args.push("--check".into());
        }
        args
    };
    assert!(run(&args(true)).is_err(), "nothing generated yet");
    run(&args(false)).unwrap();
    run(&args(true)).unwrap();
    std::fs::write(scratch.join("typescript/src/index.ts"), "// edited\n").unwrap();
    let err = run(&args(true)).unwrap_err().to_string();
    assert!(err.contains("typescript/src/index.ts"), "{err}");
    std::fs::remove_dir_all(&scratch).unwrap();
}

fn pack_with(module: &str, models: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "extension-codegen-bad-{}-{}",
        std::process::id(),
        module.len() + models.len()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{"namespace":"example","include":{"models":["models.json"],"modules":["module.json"]}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("models.json"), models).unwrap();
    std::fs::write(dir.join("module.json"), module).unwrap();
    dir
}

/// Operations outside the namespace and types the pack does not declare are refused.
#[test]
fn packs_stay_inside_their_namespace_and_types() {
    let models = r#"{"models":[{"name":"Thing","fields":[{"name":"id","type":"String"}]}]}"#;
    let outside = pack_with(
        r#"{"key":"things","methods":[{"name":"get","operation":"message.get","request":"Thing","response":"Thing"}]}"#,
        models,
    );
    let err = generate(&outside).err().unwrap().to_string();
    assert!(err.contains("outside namespace example"), "{err}");
    let unknown = pack_with(
        r#"{"key":"things","methods":[{"name":"get","operation":"example.things.get","request":"Thing","response":"Thing"}]}"#,
        r#"{"models":[{"name":"Thing","fields":[{"name":"id","type":"Strang"}]}]}"#,
    );
    let err = format!("{:#}", generate(&unknown).err().unwrap());
    assert!(err.contains("Thing.id has unknown type"), "{err}");
    let ok = pack_with(
        r#"{"key":"things","methods":[{"name":"get","operation":"example.things.get","request":"Unit","response":"Thing"}]}"#,
        models,
    );
    assert!(generate(&ok).is_ok());
    for dir in [outside, unknown, ok] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn spec_types_parse_in_either_spelling() {
    let names = BTreeSet::from(["Item".to_string(), "Kind".to_string()]);
    let enums = BTreeSet::from(["Kind".to_string()]);
    let parse = |raw| parse_type(raw, &names, &enums).unwrap();
    assert_eq!(parse("string"), (Ty::Str, false));
    assert_eq!(parse("UInt64"), (Ty::U64, false));
    assert_eq!(parse("Item?"), (Ty::Model("Item".into()), true));
    assert_eq!(
        parse("Kind[]"),
        (Ty::List(Box::new(Ty::Enum("Kind".into()))), false)
    );
    assert_eq!(parse("StringList"), (Ty::List(Box::new(Ty::Str)), false));
    assert!(parse_type("Missing", &names, &enums).is_err());
}
use std::collections::BTreeSet;
use std::fs;

use serde_json::json;

fn sdk_fixture(case: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "extension-codegen-sdk-{}-{case}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("sdk-spec");
    for path in ["models", "modules", "shared", "platforms"] {
        fs::create_dir_all(dir.join(path)).unwrap();
    }
    let source = fixture().join("spec");
    let mut manifest = spec::load(&source.join("manifest.json")).unwrap();
    manifest["ffiContractVersion"] = json!("example-ffi/v1");
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    fs::copy(
        source.join("models/items.json"),
        dir.join("models/items.json"),
    )
    .unwrap();
    fs::copy(
        source.join("shared/events.json"),
        dir.join("shared/events.json"),
    )
    .unwrap();
    let mut module = spec::load(&source.join("modules/items.json")).unwrap();
    let methods = module["methods"].as_array_mut().unwrap();
    for method in methods.iter_mut() {
        method["auth"] = json!("gateway");
        method["stability"] = json!("stable");
    }
    methods[0]["auth"] = json!("local");
    methods[2]["lifecycle"] = json!(true);
    fs::write(dir.join("modules/items.json"), module.to_string()).unwrap();
    fs::write(
        dir.join("shared/binding-rules.json"),
        r#"{"dispatchKernel":"example_kernel","apis":[],"events":[],"errors":[]}"#,
    )
    .unwrap();
    let targets = platform_sources(&spec::parse_pack(&Source::read(&dir).unwrap(), true).unwrap())
        .into_iter()
        .map(|(key, path, _)| json!({"key": key, "packagePath": "packages", "generated": path}))
        .collect::<Vec<_>>();
    fs::write(
        dir.join("platforms/targets.json"),
        json!({"platforms": targets}).to_string(),
    )
    .unwrap();
    root
}

fn sdk_args(root: &Path) -> Vec<String> {
    vec!["--sdk-root".into(), root.display().to_string()]
}

#[test]
fn sdk_indexes_and_platform_packages_share_the_source() {
    let root = sdk_fixture("check");
    let args = sdk_args(&root);
    run(&args).unwrap();
    let check = [args.as_slice(), &["--check".into()]].concat();
    run(&check).unwrap();

    let dir = root.join("bindings/contract");
    let dispatch = spec::load(&dir.join("dispatch.json")).unwrap();
    let entries = dispatch["groups"][0]["operations"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["auth"], "local");
    assert_eq!(entries[1]["auth"], "gateway");
    assert_eq!(entries[2]["lifecycle"], true);
    assert!(entries[2].get("method").is_none());
    let ops = fs::read_to_string(root.join("src/extension/dispatch/generated/ops.rs")).unwrap();
    assert!(ops.contains("op!(\"get\", Auth::LocalOnly, strict ItemsModuleHandle::get_item)"));
    assert!(ops.contains("op!(\"list\", Auth::Gateway, none ItemsModuleHandle::list_items)"));
    assert!(!ops.contains("remove_item"));

    let expected = fixture().join("expected");
    for (key, path, _) in platform_sources(
        &spec::parse_pack(&Source::read(&root.join("sdk-spec")).unwrap(), true).unwrap(),
    ) {
        assert_eq!(
            fs::read(root.join("packages").join(&path)).unwrap(),
            fs::read(expected.join(path)).unwrap(),
            "{key}"
        );
    }
    for output in [
        dir.join("apis.json"),
        root.join("packages/typescript/src/index.ts"),
    ] {
        let original = fs::read(&output).unwrap();
        fs::write(&output, "drift").unwrap();
        let error = run(&check).unwrap_err().to_string();
        assert!(
            error.contains(&*output.strip_prefix(&root).unwrap().to_string_lossy()),
            "{error}"
        );
        assert_eq!(fs::read(&output).unwrap(), b"drift");
        fs::write(&output, original).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sdk_rejects_invalid_types_and_auth_before_writing() {
    let root = sdk_fixture("invalid");
    for (file, pointer, value, diagnostic) in [
        (
            "modules/items.json",
            "/methods/0/request",
            "MissingType[]?",
            "example.items.get.request has unknown type",
        ),
        (
            "modules/items.json",
            "/methods/0/response",
            "MissingType",
            "example.items.get.response has unknown type",
        ),
        (
            "models/items.json",
            "/models/0/fields/0/type",
            "MissingType",
            "has unknown type",
        ),
        (
            "shared/events.json",
            "/events/0/payload",
            "MissingType",
            "example.item.changed.payload has unknown type",
        ),
        (
            "modules/items.json",
            "/methods/0/auth",
            "unknown",
            "example.items.get.auth: expected",
        ),
        (
            "modules/items.json",
            "/methods/2/auth",
            "unknown",
            "example.items.remove.auth: expected",
        ),
        (
            "modules/items.json",
            "/methods/1/operation",
            "example.items.get",
            "operation example.items.get is declared twice",
        ),
        (
            "shared/events.json",
            "/events/1/type",
            "example.item.changed",
            "event example.item.changed is declared twice",
        ),
    ] {
        let file = root.join("sdk-spec").join(file);
        let original = fs::read(&file).unwrap();
        let mut spec: Value = serde_json::from_slice(&original).unwrap();
        *spec.pointer_mut(pointer).unwrap() = json!(value);
        fs::write(&file, spec.to_string()).unwrap();
        for mode in [None, Some("--index")] {
            let mut args = sdk_args(&root);
            args.extend(mode.map(str::to_owned));
            let error = format!("{:#}", run(&args).unwrap_err());
            assert!(error.contains(diagnostic), "{error}");
        }
        for output in [
            "bindings",
            "packages",
            "src",
            "sdk-spec/generated",
            "sdk-spec/GENERATED.md",
        ] {
            assert!(
                !root.join(output).exists(),
                "{output} was written for {pointer}"
            );
        }
        fs::write(file, original).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sdk_rejects_missing_auth_scope_before_writing() {
    let root = sdk_fixture("missing-auth");
    let source = root.join("sdk-spec/modules/items.json");
    let original = spec::load(&source).unwrap();
    for (index, operation) in [(0, "example.items.get"), (2, "example.items.remove")] {
        let mut document = original.clone();
        document["methods"][index]
            .as_object_mut()
            .unwrap()
            .remove("auth")
            .unwrap();
        fs::write(&source, document.to_string()).unwrap();
        for mode in [None, Some("--index")] {
            let mut args = sdk_args(&root);
            args.extend(mode.map(str::to_owned));
            let error = format!("{:#}", run(&args).unwrap_err());
            assert!(
                error.contains(&format!(
                    "{operation}.auth: expected 'gateway' or 'local', got null"
                )),
                "{error}"
            );
        }
        for output in [
            "bindings",
            "packages",
            "src",
            "sdk-spec/generated",
            "sdk-spec/GENERATED.md",
        ] {
            assert!(
                !root.join(output).exists(),
                "{output} was written for {operation}"
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}
