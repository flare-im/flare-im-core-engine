//! The JS global scope (`globalThis`) a page and a Web Worker both have.
//!
//! `web_sys::window()` is `None` in a Worker, so browser HTTP goes through the
//! `fetch`, timers and `navigator.onLine` that both scopes expose.

use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::Request;

#[wasm_bindgen]
extern "C" {
    #[derive(Clone, Debug)]
    pub(crate) type GlobalScope;

    #[wasm_bindgen(method, js_name = fetch)]
    pub(crate) fn fetch_with_request(this: &GlobalScope, request: &Request) -> Promise;

    #[wasm_bindgen(method, catch, js_name = setTimeout)]
    pub(crate) fn set_timeout(
        this: &GlobalScope,
        handler: &Function,
        timeout: i32,
    ) -> Result<i32, JsValue>;

    #[wasm_bindgen(method, js_name = clearTimeout)]
    pub(crate) fn clear_timeout(this: &GlobalScope, handle: i32);
}

pub(crate) fn global_scope() -> GlobalScope {
    js_sys::global().unchecked_into()
}

/// True only when the host says it is offline; a host without `navigator.onLine` is not.
pub(crate) fn is_offline() -> bool {
    Reflect::get(&js_sys::global(), &"navigator".into())
        .and_then(|navigator| Reflect::get(&navigator, &"onLine".into()))
        .is_ok_and(|on_line| on_line.as_bool() == Some(false))
}
