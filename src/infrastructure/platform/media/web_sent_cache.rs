//! A picture this page sends is kept in the page's media cache under its new file id, so the
//! sender shows it from there instead of downloading what it just uploaded.
//!
//! Same Cache Storage entry the TypeScript media cache reads (`browserMediaCache.ts`): cache
//! `flare-im-media-v1`, key `https://flare-im.local/media/<encodeURIComponent(fileId)>`. Change
//! both together.

use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::Response;

const CACHE_NAME: &str = "flare-im-media-v1";
const KEY_PREFIX: &str = "https://flare-im.local/media/";

/// Keeps `bytes` as the page's copy of `file_id`. Best effort: a page without Cache Storage (or a
/// full one) downloads the picture when it shows it, as any receiver does.
pub(super) async fn keep_sent_picture(file_id: &str, bytes: &[u8]) {
    let file_id = file_id.trim();
    if file_id.is_empty() {
        return;
    }
    if let Err(error) = put(file_id, bytes).await {
        tracing::debug!(
            ?error,
            "keeping a sent picture in the page's media cache failed"
        );
    }
}

async fn put(file_id: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let caches = Reflect::get(&js_sys::global(), &"caches".into())?;
    if caches.is_undefined() || caches.is_null() {
        return Ok(());
    }
    let cache = call(&caches, "open", &[CACHE_NAME.into()]).await?;
    let mut body = bytes.to_vec();
    let response = Response::new_with_opt_u8_array(Some(&mut body))?;
    let key = format!(
        "{KEY_PREFIX}{}",
        String::from(js_sys::encode_uri_component(file_id))
    );
    call(&cache, "put", &[key.into(), response.into()]).await?;
    Ok(())
}

async fn call(target: &JsValue, method: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let function: Function = Reflect::get(target, &method.into())?.dyn_into()?;
    let returned = Reflect::apply(&function, target, &args.iter().collect::<js_sys::Array>())?;
    JsFuture::from(returned.dyn_into::<Promise>()?).await
}
