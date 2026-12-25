//! Blocking HTTP GET on NSURLSession (no TLS crate: the system stack does the TLS).
//! Call from a background thread only; the main thread must never wait on this.

use std::sync::mpsc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSString, NSURL, NSURLRequest, NSURLResponse, NSURLSession,
};

/// Status code and body of a completed GET. `None` on a transport error.
pub struct Reply {
    pub status: i64,
    pub body: Vec<u8>,
}

/// GET `url` with `timeout` seconds. Blocks the calling thread until the response arrives.
pub fn get(url: &str, timeout: f64) -> Option<Reply> {
    let ns_url = NSURL::URLWithString(&NSString::from_str(url))?;
    // NSURLRequest construction is safe for a valid NSURL and a finite timeout.
    let request = NSURLRequest::requestWithURL_cachePolicy_timeoutInterval(
        &ns_url,
        objc2_foundation::NSURLRequestCachePolicy::UseProtocolCachePolicy,
        timeout,
    );
    let (tx, rx) = mpsc::sync_channel::<Option<Reply>>(1);
    let completion = RcBlock::new(
        move |data: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
            let reply = if error.is_null() && !response.is_null() {
                // SAFETY: NSURLSession hands back a live response for the duration of the block.
                let response: &NSURLResponse = unsafe { &*response };
                let status = response
                    .downcast_ref::<NSHTTPURLResponse>()
                    .map(|h| h.statusCode() as i64)
                    .unwrap_or(0);
                let body = if data.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: a non-null NSData pointer from the session is valid inside the block.
                    unsafe { (*data).to_vec() }
                };
                Some(Reply { status, body })
            } else {
                None
            };
            let _ = tx.send(reply);
        },
    );
    // SAFETY: the shared session and the request are valid; the completion block is Send-safe
    // because it only moves a Sender into a channel.
    let session: Retained<NSURLSession> = NSURLSession::sharedSession();
    let task = unsafe { session.dataTaskWithRequest_completionHandler(&request, &completion) };
    task.resume();
    rx.recv().ok().flatten()
}

/// One sound file for `klacko_core::download::download_pack`: 200 is data, 404 ends the pack,
/// anything else (including a transport error) fails the download.
pub fn fetch_sound(url: &str) -> klacko_core::download::Fetch {
    use klacko_core::download::Fetch;
    match get(url, 15.0) {
        Some(r) if r.status == 200 => Fetch::Data(r.body),
        Some(r) if r.status == 404 => Fetch::NotFound,
        _ => Fetch::Failed,
    }
}
