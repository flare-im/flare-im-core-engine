use super::*;
use crate::application::commands::extension::capability_host::{
    CapabilityConsentPrompt, CapabilityHostAnswer, CapturedFile, ConsentDecision,
    DocumentCapturePrompt, FilePickPrompt, LocationFix, LocationPrompt, PluginCapabilityHost,
};
use flare_im_plugin_sdk_protocol::ui::NativeCapability;
use sha2::{Digest, Sha256};

const PREPARE: &str = "example.poll.files.prepare";
const COMPLETE: &str = "example.poll.files.complete";
const READ: &str = "example.poll.files.read_own";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8\xff\xda\x00\x02\xff\xd9";
const PDF: &[u8] = b"%PDF-1.7\n%%EOF";

type Pick = CapabilityHostAnswer<CapturedFile>;

struct Picker {
    answer: Mutex<Pick>,
    allowed: Mutex<Option<Vec<String>>>,
}

#[async_trait::async_trait]
impl PluginCapabilityHost for Picker {
    async fn consent(&self, _: CapabilityConsentPrompt) -> ConsentDecision {
        ConsentDecision::Once
    }

    async fn pick_file(&self, prompt: FilePickPrompt) -> Pick {
        *self.allowed.lock().unwrap() = Some(prompt.accept);
        self.take()
    }

    async fn locate_once(&self, _: LocationPrompt) -> CapabilityHostAnswer<LocationFix> {
        CapabilityHostAnswer::Unavailable
    }

    async fn capture_document(&self, prompt: DocumentCapturePrompt) -> Pick {
        *self.allowed.lock().unwrap() = Some(prompt.accept);
        self.take()
    }
}

impl Picker {
    fn take(&self) -> Pick {
        std::mem::replace(&mut *self.answer.lock().unwrap(), Pick::Unavailable)
    }
}

fn captured(file_name: &str, content_type: &str, bytes: &[u8]) -> Pick {
    Pick::Done(CapturedFile {
        file_name: file_name.into(),
        content_type: content_type.into(),
        bytes: bytes.into(),
    })
}

async fn setup() -> (Fixture, String, Arc<Picker>) {
    let mut manifest = bundle_json();
    manifest.capabilities = [
        NativeCapability::SelectFile,
        NativeCapability::SelectImage,
        NativeCapability::DocumentCapture,
    ]
    .into();
    manifest
        .permissions
        .insert(flare_im_plugin_sdk_protocol::bridge::BridgePermission::MediaRead);
    manifest.uploads = serde_json::from_value(json!([
        {"id": "photo", "accept": ["image/png"], "maxBytes": 32, "protected": false,
         "upload": {"prepareOperation": PREPARE, "completeOperation": COMPLETE, "purpose": "photo"},
         "readOperation": READ},
        {"id": "proof", "accept": ["application/pdf", "image/jpeg"], "maxBytes": 32, "protected": true,
         "upload": {"prepareOperation": PREPARE, "completeOperation": COMPLETE, "purpose": "proof"},
         "readOperation": READ}
    ])).unwrap();
    let bytes = archive_with(10, &manifest);
    let mut served = entry(&bytes);
    served.uploads = manifest.uploads;
    served.permissions = manifest.permissions;
    let (f, _) = fixture_with(&bytes, served).await;
    let kit = serde_json::to_value(flare_im_plugin_sdk_protocol::ui::engine_vocabulary()).unwrap();
    let profile = crate::runtime::extension::host::parse_profile(
        json!({"platform": "web", "kitVocabulary": kit,
              "nativeAllowlist": ["selectFile", "selectImage", "documentCapture"],
              "bundleRuntime": {"bridge": 1, "engine": "browser", "engineMajor": 120}}),
        &crate::runtime::extension::host::AppIdentity::default(),
    )
    .unwrap();
    f.api.plugin_host.set(profile);
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog["plugins"][0];
        plugin["extensions"]["nativeCapabilities"] = json!(manifest.capabilities);
        plugin["operations"] = json!([PREPARE, COMPLETE, READ]);
        plugin["queryOperations"] = json!([READ]);
    }
    let picker = Arc::new(Picker {
        answer: Mutex::new(Pick::Unavailable),
        allowed: Mutex::new(None),
    });
    f.api.plugin_host.capability_host.set(Some(picker.clone()));
    let session = greeted(&f).await;
    (f, session, picker)
}

async fn invoke(f: &Fixture, session: &str, name: &str, params: Value, gesture: bool) -> Value {
    answer(
        &bridge(
            f,
            session,
            request(
                "pick",
                "host.capability",
                json!({
                    "name": name, "params": params
                }),
            ),
            gesture,
        )
        .await,
    )
}

#[tokio::test]
async fn uploads_to_private_storage_from_a_page_without_form_inputs() {
    let (f, session, picker) = setup().await;
    let base = f.api.http.as_ref().unwrap().url_for("/").await.unwrap();
    let origin = base.trim_end_matches('/');
    let signature = "a".repeat(64);
    for (id, name, slot, file_name, mime, bytes) in [
        (
            "file:photo",
            "selectImage",
            "photo",
            "photo.png",
            "image/png",
            PNG,
        ),
        (
            "file:pdf",
            "selectFile",
            "proof",
            "proof.pdf",
            "application/pdf",
            PDF,
        ),
        (
            "file:jpeg",
            "documentCapture",
            "proof",
            "proof.jpg",
            "image/jpeg",
            JPEG,
        ),
    ] {
        *picker.answer.lock().unwrap() = captured(file_name, mime, bytes);
        f.answer(PREPARE, vec![json!({
            "fileId": id, "uploadUrl": format!("{origin}/private/slot?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature={signature}"),
            "contentType": mime, "sizeBytes": bytes.len(), "sha256": hex::encode(Sha256::digest(bytes)), "ready": false
        })]);
        f.answer(COMPLETE, vec![json!({"fileId": id})]);
        let reply = invoke(&f, &session, name, json!({"upload":slot}), true).await;
        assert_eq!(
            reply["result"],
            json!({"fileId":id,"contentType":mime,"size":bytes.len()}),
            "{reply}"
        );
        let prepare = f.calls_to(PREPARE);
        let last = prepare.last().unwrap();
        assert_eq!(last["expectedAppId"], "201");
        assert_eq!(last["expectedUserId"], "u1");
        assert_eq!(last["payload"]["purpose"], slot);
        assert_eq!(&f.uploads.lock().unwrap().last().unwrap().2, bytes);
    }

    let context = f
        .api
        .plugin_host
        .bundles
        .sessions
        .with(&session, |session| session.context.clone())
        .unwrap();
    let uploads = &f.api.plugin_host.uploads;
    assert!(uploads.owns_readable(&context, "file:photo"));
    assert!(!uploads.owns_readable(&context, "file:pdf"));
    for scoped in [
        crate::extension::capability::bundle::broker::SessionContext {
            app_id: "other".into(),
            ..context.clone()
        },
        crate::extension::capability::bundle::broker::SessionContext {
            viewer: "other".into(),
            ..context.clone()
        },
        crate::extension::capability::bundle::broker::SessionContext {
            contribution_id: "example.poll.other".into(),
            ..context.clone()
        },
        crate::extension::capability::bundle::broker::SessionContext {
            plugin_id: "example.other".into(),
            ..context.clone()
        },
        crate::extension::capability::bundle::broker::SessionContext {
            bundle_id: "other".into(),
            ..context.clone()
        },
    ] {
        assert!(!uploads.owns_readable(&scoped, "file:photo"));
    }
    let denied = answer(
        &bridge(
            &f,
            &session,
            request("read", "media.read", json!({"fileId":"file:pdf"})),
            false,
        )
        .await,
    );
    assert_eq!(denied["error"]["code"], "not_found");
}

#[tokio::test]
async fn upload_slot_rejections_do_not_dispatch_prepare() {
    let (f, session, picker) = setup().await;
    for (name, params, gesture, code) in [
        (
            "selectFile",
            json!({"upload":"proof"}),
            false,
            "gesture_required",
        ),
        (
            "selectFile",
            json!({"into":"proof"}),
            true,
            "invalid_params",
        ),
        (
            "selectFile",
            json!({"upload":"other"}),
            true,
            "permission_denied",
        ),
        (
            "selectImage",
            json!({"upload":"proof"}),
            true,
            "permission_denied",
        ),
        (
            "documentCapture",
            json!({"upload":"photo"}),
            true,
            "permission_denied",
        ),
        ("selectFile", json!({"upload":"proof"}), true, "unavailable"),
    ] {
        let reply = invoke(&f, &session, name, params, gesture).await;
        assert_eq!(reply["error"]["code"], code, "{reply}");
    }
    for (file, code) in [
        (
            captured("fake.jpg", "application/pdf", PDF),
            "invalid_params",
        ),
        (
            captured("too-big.pdf", "application/pdf", &[PDF, &[0; 64]].concat()),
            "invalid_params",
        ),
        (Pick::Cancelled, "cancelled"),
    ] {
        *picker.answer.lock().unwrap() = file;
        let reply = invoke(&f, &session, "selectFile", json!({"upload":"proof"}), true).await;
        assert_eq!(reply["error"]["code"], code, "{reply}");
    }
    let detail = open_with_card(&f, "detail", None).await;
    let detail = detail["sessionId"].as_str().unwrap();
    bridge(&f, detail, request("hello", "host.hello", json!({})), false).await;
    let reply = invoke(&f, detail, "selectFile", json!({"upload":"proof"}), true).await;
    assert_eq!(reply["error"]["code"], "permission_denied", "{reply}");

    f.errors.lock().unwrap().insert(
        flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION.into(),
        (503, "offline".into()),
    );
    let reply = invoke(&f, &session, "selectFile", json!({"upload":"proof"}), true).await;
    assert_eq!(reply["error"]["code"], "unavailable", "{reply}");
    f.errors.lock().unwrap().clear();
    *f.catalog.lock().unwrap() = catalog(None, "0.2.0");
    let reply = invoke(&f, &session, "selectFile", json!({"upload":"proof"}), true).await;
    assert_eq!(reply["error"]["code"], "revoked", "{reply}");
    assert!(f.calls_to(PREPARE).is_empty());
}
