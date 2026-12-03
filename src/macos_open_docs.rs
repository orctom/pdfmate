//! Handle macOS "open document" Apple Events (`odoc`).
//!
//! winit installs its own `NSApplicationDelegate` that neither implements
//! `application:openFiles:` nor any `odoc` handling, so double-clicking a
//! file in Finder surfaces a system error dialog.
//!
//! Fix: register our own `kAEOpenDocuments` handler on the shared
//! `NSAppleEventManager` — but only AFTER AppKit has finished app startup,
//! because registering earlier just gets overwritten by AppKit's own
//! handler (that's why the handler never fired in the first attempt).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_foundation::{MainThreadMarker, NSAppleEventManager, NSObject, NSObjectProtocol};

static PENDING_OPEN_DOCS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Take all file paths queued by the open-documents handling.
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

static HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Register the `odoc` Apple Event handler on the shared manager.
///
/// Must be called AFTER AppKit/NSApp are initialized: AppKit installs its
/// own `kAEOpenDocuments` handler during app startup, and registering
/// earlier just gets overwritten (which is why the manager handler never
/// fired before). Registering late replaces AppKit's handler with ours, so
/// double-clicked documents are delivered to us instead of erroring.
pub fn install_open_docs_manager_handler() {
    if HANDLER_INSTALLED.load(Ordering::SeqCst) {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let manager = NSAppleEventManager::sharedAppleEventManager();
    let handler = OpenDocsHandler::new(mtm);
    let handler_any: Retained<AnyObject> = unsafe { Retained::cast_unchecked(handler) };

    unsafe {
        manager.setEventHandler_andSelector_forEventClass_andEventID(
            &handler_any,
            sel!(handleOpenEvent:withReplyEvent:),
            AE_EVENT_CLASS_OPEN_DOCUMENTS,
            AE_EVENT_CLASS_OPEN_DOCUMENTS,
        );
    }
    // The manager keeps only a raw pointer to the handler; intentionally
    // leak the retained object for the lifetime of the app.
    std::mem::forget(handler_any);
    HANDLER_INSTALLED.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// ObjC handler class
// ---------------------------------------------------------------------------

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct OpenDocsHandler;

    unsafe impl NSObjectProtocol for OpenDocsHandler {}

    impl OpenDocsHandler {
        // The Apple Event handler selector registered below.
        #[unsafe(method(handleOpenEvent:withReplyEvent:))]
        unsafe fn handle_open_event_with_reply_event(
            &self,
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
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: The signature of `NSObject`'s `init` method is correct.
        unsafe { msg_send![super(this), init] }
    }
}

/// `keyDirectObject` (`'----'`).
const KEY_DIRECT_OBJECT: u32 = 0x2D2D_2D2D;
/// `typeFileURL` (`'furl'`).
const TYPE_FILE_URL: u32 = 0x6675_726C;
/// Apple event class & id for the "open documents" suite (`'odoc'`).
const AE_EVENT_CLASS_OPEN_DOCUMENTS: u32 = 0x6F64_6F63;

/// Queue file paths passed as launch arguments (cold start).
pub fn queue_launch_argument_paths() {
    for arg in std::env::args().skip(1) {
        let path = PathBuf::from(arg);
        if path.is_file() {
            queue_open_doc(path);
        }
    }
}
