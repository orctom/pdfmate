//! Handle macOS "open document" requests (Finder double-click / "Open With").
//!
//! winit installs its own `NSApplicationDelegate` ("WinitApplicationDelegate")
//! which implements neither `application:openFiles:` nor `application:openURLs:`.
//! When LaunchServices asks such an app to open a document, AppKit has no
//! delegate method to call and reports that the application cannot open it.
//!
//! We add the two delegate methods to winit's delegate class at runtime with
//! `class_addMethod`. AppKit then delivers opened documents to us through the
//! standard path, for both launch-time (cold start) and already-running events.
//! The delegate's class identity is untouched (no subclass, no replacement), so
//! winit's `ApplicationDelegate::get` check keeps passing.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::NSApplication;
use objc2_foundation::{MainThreadMarker, NSArray, NSString, NSURL};

static PENDING_OPEN_DOCS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static METHODS_INSTALLED: AtomicBool = AtomicBool::new(false);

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
    log::debug!("open document: queued {path:?}");
    PENDING_OPEN_DOCS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path);
}

type OpenFilesImp =
    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut NSArray<NSString>);
type OpenUrlsImp =
    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut NSArray<NSURL>);

/// Add `application:openFiles:` / `application:openURLs:` to winit's app
/// delegate class. Idempotent; the first successful call does the work.
pub fn install_open_document_handlers() {
    if METHODS_INSTALLED.load(Ordering::SeqCst) {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        return;
    };
    let delegate: &AnyObject = delegate.as_ref();
    let class = delegate.class();

    let files_fn: OpenFilesImp = open_files_imp;
    let urls_fn: OpenUrlsImp = open_urls_imp;

    // SAFETY: encodings match the ObjC signatures (`v@:@@`): void return,
    // self, _cmd, NSApplication*, NSArray*.
    let added_files = unsafe {
        class_addMethod(
            class as *const _ as *mut _,
            sel!(application:openFiles:),
            std::mem::transmute::<OpenFilesImp, Imp>(files_fn),
            c"v@:@@".as_ptr(),
        )
    };
    let added_urls = unsafe {
        class_addMethod(
            class as *const _ as *mut _,
            sel!(application:openURLs:),
            std::mem::transmute::<OpenUrlsImp, Imp>(urls_fn),
            c"v@:@@".as_ptr(),
        )
    };

    if added_files.as_bool() || added_urls.as_bool() {
        log::debug!(
            "open document: installed delegate handlers on {} (files={}, urls={})",
            class.name().to_string_lossy(),
            added_files.as_bool(),
            added_urls.as_bool(),
        );
    }
    // If the methods already exist (e.g. a future winit adds them), there is
    // nothing to do; the app still opens documents.
    METHODS_INSTALLED.store(true, Ordering::SeqCst);
}

/// ObjC `-[<delegate> application:openFiles:]`: legacy path used by Finder
/// for apps whose document types are file-based.
unsafe extern "C-unwind" fn open_files_imp(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
    files: *mut NSArray<NSString>,
) {
    let Some(files) = files.as_ref() else {
        return;
    };
    for index in 0..files.count() {
        let name = files.objectAtIndex(index);
        let path = PathBuf::from(name.to_string());
        queue_open_doc(path);
    }
}

/// ObjC `-[<delegate> application:openURLs:]`: modern path used on 10.13+.
unsafe extern "C-unwind" fn open_urls_imp(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
    urls: *mut NSArray<NSURL>,
) {
    let Some(urls) = urls.as_ref() else {
        return;
    };
    for index in 0..urls.count() {
        let url = urls.objectAtIndex(index);
        if let Some(path) = url.path() {
            let path = PathBuf::from(path.to_string());
            queue_open_doc(path);
        }
    }
}

/// Queue file paths passed as launch arguments (some launch paths provide
/// them; LaunchServices document opens normally arrive via the delegate).
pub fn queue_launch_argument_paths() {
    for arg in std::env::args().skip(1) {
        let path = PathBuf::from(arg);
        if path.is_file() {
            queue_open_doc(path);
        }
    }
}
