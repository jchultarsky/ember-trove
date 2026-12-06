//! The browser side of the anonymous usage counters (`common::usage`).
//!
//! Pages are counted from the router (`Layout` calls [`visit`] on every
//! path change), actions where the app does them ([`did`], after a
//! success). Counts wait in memory and go out about once a minute and when
//! the page is hidden. Nothing is stored on the device, and a send that
//! fails is dropped: these are statistics, not data.

use std::cell::RefCell;

use common::usage::{Action, Page, Recorder, UsageBatch};

thread_local! {
    static PENDING: RefCell<Recorder> = RefCell::new(Recorder::default());
}

/// How often waiting counts are sent, in ms.
pub const SEND_EVERY_MS: u32 = 60_000;

/// The app shows `path` (a pathname, no query).
pub fn visit(path: &str) {
    let page = Page::of_url_path(path);
    PENDING.with(|r| r.borrow_mut().visit(page));
}

/// `action` succeeded.
pub fn did(action: Action) {
    PENDING.with(|r| r.borrow_mut().did(action));
}

fn take() -> UsageBatch {
    PENDING.with(|r| r.borrow_mut().take())
}

/// Send what is waiting, through the usual request path (a 401 renews the
/// session first).
pub fn send() {
    let batch = take();
    if batch.is_empty() {
        return;
    }
    post(batch);
}

fn post(batch: UsageBatch) {
    wasm_bindgen_futures::spawn_local(async move {
        // Best effort: a failed send loses a minute of counts, nothing else.
        let _ = crate::api::post_empty("/usage", &batch).await;
    });
}

/// Send what is waiting as the page goes away: a beacon outlives the page,
/// where a fetch may be cut off. Same origin, so the session cookie goes
/// with it; a 401 is not renewed (the counts are dropped).
pub fn send_on_leave() {
    let batch = take();
    if batch.is_empty() {
        return;
    }
    let Ok(json) = serde_json::to_string(&batch) else {
        return;
    };
    let parts = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(&json));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/json");
    let sent = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options)
        .ok()
        .and_then(|blob| {
            web_sys::window()?
                .navigator()
                .send_beacon_with_opt_blob(&crate::api::api_url("/usage"), Some(&blob))
                .ok()
        })
        .unwrap_or(false);
    if !sent {
        // No beacon, or the browser refused it: an ordinary send.
        post(batch);
    }
}
