use js_sys::Promise;
use rune::{Any, ContextError, Module, VmError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen(
    inline_js = "export function js_sleep(ms) { return new Promise(resolve => setTimeout(resolve, ms)); }"
)]
extern "C" {
    fn js_sleep(ms: i32) -> Promise;
}

/// The wasm 'time' module.
pub fn module() -> Result<Module, ContextError> {
    let mut m = Module::with_crate("time")?;
    m.ty::<Duration>()?;
    m.function("from_secs", Duration::from_secs)
        .build_associated::<Duration>()?;
    m.function("sleep", sleep).build()?;
    Ok(m)
}

#[derive(Any)]
#[rune(item = ::time)]
struct Duration(i32);

impl Duration {
    fn from_secs(value: i64) -> Result<Self, VmError> {
        let millis = i32::try_from(value)
            .ok()
            .and_then(|secs| secs.checked_mul(1000));

        match millis {
            Some(millis) => Ok(Self(millis)),
            None => Err(VmError::panic("Duration is out of range")),
        }
    }
}

async fn sleep(duration: Duration) -> Result<(), VmError> {
    let promise = js_sleep(duration.0);
    let js_fut = JsFuture::from(promise);

    if js_fut.await.is_err() {
        return Err(VmError::panic("Sleep errored"));
    }

    Ok(())
}
