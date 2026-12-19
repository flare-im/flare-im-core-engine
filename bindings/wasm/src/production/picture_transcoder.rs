//! 发图时的图片变体（Web）。策略、选哪种变体、blurhash 都在核心里算；页面只提供浏览器的编解码
//! （`createImageBitmap` + `OffscreenCanvas.convertToBlob`），wasm 里不带编解码器。
//!
//! 页面装的函数收到 `{bytes, mimeType, thumbnail, compressed, sampleEdge}`（`thumbnail` /
//! `compressed` 为 `{edge, quality}` 或 `null`，quality 取 0–1），返回（或 Promise 给出）
//! `{width, height, thumbnail, compressed, sample: {width, height, rgb}}`，解不了返回 `null`。
//! 函数出错或返回不对时图片原样发出。JS 函数不能跨线程，同续期回调按运行时 ID 存在线程局部表里。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use flare_im_core_engine::prelude::{
    CopyImageSource, EncodedImage, ImageVariantMode, ImageVariantPolicy, ImageVariants,
    MediaTranscoder, UploadInput, admitted_image_header, blurhash, inline_picture_bytes,
    picture_variant_plan,
};
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
use flare_im_core_protocol::common::ImageFormat;
use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

thread_local! {
    static DRAWERS: RefCell<HashMap<u64, Rc<Function>>> = RefCell::new(HashMap::new());
}

/// 装上或卸下运行时 `runtime_id` 的图片编解码函数；返回是否装上。
pub fn set_picture_drawer(runtime_id: u64, drawer: Option<Function>) -> bool {
    DRAWERS.with(|slot| {
        let mut drawers = slot.borrow_mut();
        match drawer {
            Some(drawer) => {
                drawers.insert(runtime_id, Rc::new(drawer));
                true
            }
            None => {
                drawers.remove(&runtime_id);
                false
            }
        }
    })
}

pub fn clear_picture_drawer(runtime_id: u64) {
    set_picture_drawer(runtime_id, None);
}

/// 核心持有的转码：只记运行时 ID，调用时再取页面的函数。
pub struct WasmPictureTranscoder {
    runtime_id: u64,
}

impl WasmPictureTranscoder {
    pub fn new(runtime_id: u64) -> Self {
        Self { runtime_id }
    }
}

#[async_trait::async_trait(?Send)]
impl MediaTranscoder for WasmPictureTranscoder {
    async fn image_to_png(
        &self,
        source: CopyImageSource<'_>,
        max_edge: Option<u32>,
    ) -> Result<Option<EncodedImage>> {
        let drawer = self.drawer().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "flare.media.image_copy_unavailable",
            )
        })?;
        let CopyImageSource::Remote {
            file_id,
            reference,
            session,
        } = source
        else {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "flare.media.image_copy_unavailable",
            ));
        };
        let (partition, generation) = session.active_scope()?;
        let load = Object::new();
        set(&load, "operation", "copySource".into());
        set(&load, "fileId", file_id.into());
        set(&load, "preview", max_edge.is_some().into());
        set(&load, "conversationId", reference.conversation_id().into());
        set(&load, "accountPartition", partition.into());
        set(&load, "sessionGeneration", generation.to_string().into());
        set(
            &load,
            "messageSeq",
            reference.message_seq().to_string().into(),
        );
        let loaded = call(&drawer, &load).await;
        session.active_scope()?;
        let bytes = loaded
            .map_err(|error| copy_source_error(&error))?
            .dyn_into::<Uint8Array>()
            .map_err(|_| {
                CoreSdkError::localized(
                    ErrorCode::OperationNotSupported,
                    "flare.media.image_copy_unavailable",
                )
            })?;
        if u64::from(bytes.length()) > ImageVariantPolicy::MAX_SOURCE_BYTES {
            return Err(CoreSdkError::localized(
                ErrorCode::ResourceExhausted,
                "flare.media.image_copy_download_failed",
            ));
        }
        let Some(header) = ImageVariantPolicy::copy_header(&bytes.to_vec(), max_edge)? else {
            return Ok(None);
        };
        let encode = Object::new();
        set(&encode, "operation", "copyPng".into());
        set(&encode, "bytes", bytes.into());
        set(&encode, "mimeType", mime_type(header.format).into());
        if let Some(edge) = max_edge {
            set(&encode, "maxEdge", edge.into());
        }
        session.active_scope()?;
        let drawn = call(&drawer, &encode).await;
        session.active_scope()?;
        let drawn = drawn.map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::MessageFormatError,
                "flare.media.image_copy_decode_failed",
            )
        })?;
        image(&drawn)
            .filter(|png| {
                png.bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                    && admitted_image_header(&png.bytes).is_some_and(|header| {
                        (header.width, header.height) == (png.width, png.height)
                            && ImageVariantPolicy::admits_copy_source(
                                header.width,
                                header.height,
                                max_edge,
                            )
                            && max_edge.is_none_or(|edge| header.width.max(header.height) == edge)
                    })
            })
            .map(Some)
            .ok_or_else(|| {
                CoreSdkError::localized(
                    ErrorCode::MessageFormatError,
                    "flare.media.image_copy_decode_failed",
                )
            })
    }

    async fn image_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        self.make_variants(source, ImageVariantMode::Single { send_original })
            .await
    }

    async fn image_group_item_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        self.make_variants(source, ImageVariantMode::Group { send_original })
            .await
    }
}

impl WasmPictureTranscoder {
    fn drawer(&self) -> Option<Rc<Function>> {
        DRAWERS.with(|slot| slot.borrow().get(&self.runtime_id).cloned())
    }

    async fn make_variants(
        &self,
        source: &UploadInput,
        mode: ImageVariantMode,
    ) -> Result<Option<ImageVariants>> {
        let Some(bytes) = inline_picture_bytes(source) else {
            return Ok(None);
        };
        let Some((header, plan)) = picture_variant_plan(&bytes, mode) else {
            return Ok(None);
        };
        let Some(drawer) = self.drawer() else {
            return Ok(None);
        };
        let target = |wanted: bool, edge: u32, quality: u8| -> JsValue {
            if !wanted {
                return JsValue::NULL;
            }
            let target = Object::new();
            set(&target, "edge", edge.into());
            set(&target, "quality", (f64::from(quality) / 100.0).into());
            target.into()
        };
        let request = Object::new();
        set(&request, "bytes", Uint8Array::from(bytes.as_slice()).into());
        set(&request, "mimeType", mime_type(header.format).into());
        set(
            &request,
            "thumbnail",
            target(
                plan.thumbnail,
                ImageVariantPolicy::THUMBNAIL_EDGE,
                ImageVariantPolicy::THUMBNAIL_QUALITY,
            ),
        );
        set(
            &request,
            "compressed",
            target(
                plan.compress,
                ImageVariantPolicy::ORIGINAL_EDGE,
                ImageVariantPolicy::ORIGINAL_QUALITY,
            ),
        );
        set(
            &request,
            "sampleEdge",
            ImageVariantPolicy::BLURHASH_SAMPLE_EDGE.into(),
        );
        let drawn = match call(&drawer, &request).await {
            Ok(drawn) => drawn,
            Err(error) => {
                tracing::warn!(
                    ?error,
                    "the page's picture drawer failed; sending as picked"
                );
                return Ok(None);
            }
        };
        Ok(variants(bytes.len(), &drawn))
    }
}

fn copy_source_error(error: &JsValue) -> CoreSdkError {
    let code = match get(error, "code").as_string().as_deref() {
        Some(code) if code == ErrorCode::PermissionDenied.as_str() => ErrorCode::PermissionDenied,
        Some("resourceExhausted" | "RESOURCE_EXHAUSTED") => ErrorCode::ResourceExhausted,
        Some("operation.not_supported" | "OPERATION_NOT_SUPPORTED") => {
            ErrorCode::OperationNotSupported
        }
        Some("NETWORK_TIMEOUT" | "OPERATION_TIMEOUT" | "wasm.invoke_timeout") => {
            ErrorCode::NetworkTimeout
        }
        _ => ErrorCode::ServiceUnavailable,
    };
    CoreSdkError::localized(code, "flare.media.image_copy_download_failed")
}

async fn call(drawer: &Function, request: &Object) -> std::result::Result<JsValue, JsValue> {
    let returned = drawer.call1(&JsValue::NULL, request)?;
    if returned.is_instance_of::<Promise>() {
        JsFuture::from(returned.unchecked_into::<Promise>()).await
    } else {
        Ok(returned)
    }
}

/// What the page drew, as the core uploads it; `None` when it drew nothing or answered wrongly.
fn variants(file_len: usize, drawn: &JsValue) -> Option<ImageVariants> {
    if drawn.is_null() || drawn.is_undefined() {
        return None;
    }
    let sample = get(drawn, "sample");
    let (sample_width, sample_height) = (number(&sample, "width")?, number(&sample, "height")?);
    let rgb = get(&sample, "rgb").dyn_into::<Uint8Array>().ok()?.to_vec();
    let thumbnail = image(&get(drawn, "thumbnail"));
    let compressed = image(&get(drawn, "compressed"));
    Some(ImageVariantPolicy::variants(
        file_len,
        (number(drawn, "width")?, number(drawn, "height")?),
        blurhash(sample_width, sample_height, &rgb),
        thumbnail,
        compressed,
    ))
}

fn image(value: &JsValue) -> Option<EncodedImage> {
    let bytes = get(value, "bytes").dyn_into::<Uint8Array>().ok()?.to_vec();
    (!bytes.is_empty()).then_some(())?;
    Some(EncodedImage {
        bytes,
        width: number(value, "width")?,
        height: number(value, "height")?,
    })
}

fn get(value: &JsValue, key: &str) -> JsValue {
    if !value.is_object() {
        return JsValue::UNDEFINED;
    }
    Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

fn number(value: &JsValue, key: &str) -> Option<u32> {
    let number = get(value, key).as_f64()?;
    ((1.0..=f64::from(u32::MAX)).contains(&number) && number.fract() == 0.0)
        .then_some(number as u32)
}

fn set(target: &Object, key: &str, value: JsValue) {
    // Setting a plain property on a fresh object cannot fail.
    let _ = Reflect::set(target, &JsValue::from_str(key), &value);
}

fn mime_type(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::Webp => "image/webp",
        _ => "image/png",
    }
}
