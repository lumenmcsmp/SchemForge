//! Process-wide cancellation: set by Ctrl+C or the demo's `/stop`, polled by the backends.

use std::sync::atomic::{AtomicBool, Ordering};

static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn request() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub fn reset() {
    CANCEL.store(false, Ordering::SeqCst);
}

pub fn is_cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
}

#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn is_cancel(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Cancelled>().is_some()
}
