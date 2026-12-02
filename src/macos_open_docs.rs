//! Handle macOS "open document" Apple Events (`odoc`).
//!
//! winit does not install an Apple Event handler, so double-clicking a file
//! in Finder (which sends an `odoc` event to the running instance) would
//! surface a system error dialog. We register our own handler via
//! `NSAppleEventManager` and queue the file paths for the app to open.

use std::path::PathBuf;
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AllocAnyThread as _;
use objc2::{define_class, msg_send, sel};
use objc2_foundation::{NSObject, NSObjectProtocol};

/// Apple event class & id for the "open documents" suite (`'odoc'`).
const AE_EVENT_CLASS_OPEN_DOCUMENTS: u32 = 0x6F64_6F63;
/// `keyDirectObject` (`'----'`).
const KEY_DIRECT_OBJECT: u32 = 0x2D2D_2D2D;
/// `typeFileURL` (`'furl'`).
const TYPE_FILE_URL: u32 = 0x6675_726C;

static PENDING_OPEN_DOCS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Take all file paths queued by the Apple Event handler.
pub fn take_pending_open_docs() -> Vec<PathBuf> {
    PENDING_OPEN_DOCS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .collect()
}

/// Queue a file path from anywhere (used by the launch-argument path too).
pub fn queue_open_doc(path: PathBuf) {
    PENDING_OPEN_DOCS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path);
}

// ---------------------------------------------------------------------------
// ObjC handler
// ---------------------------------------------------------------------------

define_class!(
    #[unsafe(super = NSObject)]
    struct OpenDocsHandler;

    unsafe impl NSObjectProtocol for OpenDocsHandler {}

    impl OpenDocsHandler {
        // The Apple Event handler selector registered below.
        #[unsafe(method(handleOpenEvent:withReplyEvent:))]
        unsafe fn handle_open_event_with_reply_event(
            &self,
            _cmd: objc2::runtime::Sel,
            event: &objc2_foundation::NSAppleEventDescriptor,
            _reply: &objc2_foundation::NSAppleEventDescriptor,
        ) {
            let Some(list) = event.paramDescriptorForKeyword(KEY_DIRECT_OBJECT) else {
                log::warn!("odoc event without direct object");
                return;
            };
            let count = list.numberOfItems();
            for index in 1..=count {
                let Some(item) = list.descriptorAtIndex(index) else {
                    continue;
                };
                // Items are file URL / file system reference descriptors.
                if let Some(url) = item.fileURLValue() {
                    if let Some(path) = url.path() {
                        let path = PathBuf::from(path.to_string());
                        log::debug!("odoc: queued {path:?}");
                        queue_open_doc(path);
                        continue;
                    }
                }
                // Fall back to coercing the descriptor to a file URL.
                if let Some(coerced) = item.coerceToDescriptorType(TYPE_FILE_URL) {
                    if let Some(url) = coerced.fileURLValue() {
                        if let Some(path) = url.path() {
                            let path = PathBuf::from(path.to_string());
                            log::debug!("odoc (coerced): queued {path:?}");
                            queue_open_doc(path);
                        }
                    }
                }
            }
        }
    }
);

impl OpenDocsHandler {
    fn new() -> Retained<Self> {
        unsafe { msg_send![Self::alloc(), init] }
    }
}

/// Register the `odoc` Apple Event handler on the shared application.
/// Must be called on the main thread before any documents are opened.
pub fn install_open_docs_handler() {
    let manager = objc2_foundation::NSAppleEventManager::sharedAppleEventManager();
    let handler = OpenDocsHandler::new();
    // The handler object must stay alive for the lifetime of the app.
    let handler_any: Retained<AnyObject> = unsafe { Retained::cast_unchecked(handler) };

    unsafe {
        manager.setEventHandler_andSelector_forEventClass_andEventID(
            &handler_any,
            sel!(handleOpenEvent:withReplyEvent:),
            AE_EVENT_CLASS_OPEN_DOCUMENTS,
            AE_EVENT_CLASS_OPEN_DOCUMENTS,
        );
    }
    // The Apple Event manager keeps only a raw pointer to the handler, so
    // intentionally leak the retained object for the lifetime of the app.
    std::mem::forget(handler_any);
}
