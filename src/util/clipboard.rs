use crate::error::AppError;

/// Test-only recorder behind the clipboard, compiled only for `tui-test-support`.
///
/// Thread-local on purpose: the render families run many tests in one process,
/// and a process-global sink would let two of them read each other's writes.
/// Each test owns its own thread, so its recorder is private to it.
#[cfg(feature = "tui-test-support")]
mod recorder {
    use std::cell::RefCell;

    thread_local! {
        static WRITTEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static READABLE: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub(super) fn record(text: &str) {
        WRITTEN.with(|written| written.borrow_mut().push(text.to_string()));
    }

    pub(super) fn readable() -> Option<String> {
        READABLE.with(|readable| readable.borrow().clone())
    }

    /// Drain what this thread's clipboard was given, oldest first.
    pub fn take_written() -> Vec<String> {
        WRITTEN.with(|written| std::mem::take(&mut *written.borrow_mut()))
    }

    /// Install what `read_from_clipboard` answers on this thread.
    pub fn set_readable(text: &str) {
        READABLE.with(|readable| *readable.borrow_mut() = Some(text.to_string()));
    }
}

#[cfg(feature = "tui-test-support")]
pub use recorder::{set_readable, take_written};

#[cfg(all(feature = "arboard", not(feature = "tui-test-support")))]
pub fn copy_to_clipboard(text: &str) -> Result<(), AppError> {
    arboard::Clipboard::new()
        .map_err(|e| AppError::Clipboard(e.to_string()))?
        .set_text(text)
        .map_err(|e| AppError::Clipboard(e.to_string()))
}

#[cfg(all(not(feature = "arboard"), not(feature = "tui-test-support")))]
pub fn copy_to_clipboard(_text: &str) -> Result<(), AppError> {
    Err(AppError::Clipboard(
        "clipboard support not enabled".to_string(),
    ))
}

/// Under the test seam the clipboard records instead of reaching the system.
///
/// The system clipboard is process-global state that parallel tests race on,
/// which is why the composer's copy verbs could previously be observed only
/// through a toast. Recording lets a test assert the exact text the verb
/// copied, and keeps the real clipboard out of the test process entirely.
#[cfg(feature = "tui-test-support")]
pub fn copy_to_clipboard(text: &str) -> Result<(), AppError> {
    recorder::record(text);
    Ok(())
}

#[cfg(all(feature = "arboard", not(feature = "tui-test-support")))]
pub fn read_from_clipboard() -> Option<String> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut c| c.get_text().ok())
}

#[cfg(all(not(feature = "arboard"), not(feature = "tui-test-support")))]
pub fn read_from_clipboard() -> Option<String> {
    None
}

#[cfg(feature = "tui-test-support")]
pub fn read_from_clipboard() -> Option<String> {
    recorder::readable()
}
