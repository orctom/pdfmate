//! Handle macOS "open document" Apple Events (`odoc`).
//!
//! winit installs its own `NSApplicationDelegate` that neither implements
//! `application:openFiles:` nor any `odoc` handling, so double-clicking a
//! file in Finder surfaces a system error dialog.
//!
//! Fix: wrap the app delegate in a proxy object that
//! - implements `application:openFiles:` (queues the paths), and
//! - forwards everything else to the original delegate
//!   (`forwardingTargetForSelector:`).
//!
//! The proxy is installed over the real delegate after eframe/winit set it
//! up; launching with launch-argument file paths is handled separately.

use std::path::PathBuf;
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, MainThreadOnly};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString};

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

/// The original (winit) application delegate as a raw pointer, with a
/// deliberately leaked +1 retain count keeping it alive.
static ORIGINAL_DELEGATE: Mutex<usize> = Mutex::new(0);

static PROXY_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn original_delegate() -> *mut AnyObject {
    let ptr = *ORIGINAL_DELEGATE.lock().unwrap_or_else(|e| e.into_inner());
    ptr as *mut AnyObject
}

define_class!(
    /// Proxy NSApp delegate: forwards every message to the original winit
    /// delegate, and additionally implements `application:openFiles:` so
    /// double-clicked documents reach the app (winit doesn't handle odoc).
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Retained<AnyObject>]
    struct AppDelegateProxy;

    unsafe impl NSObjectProtocol for AppDelegateProxy {}

    impl AppDelegateProxy {
        #[unsafe(method(forwardingTargetForSelector:))]
        unsafe fn forwarding_target_for_selector(
            &self,
            selector: objc2::runtime::Sel,
        ) -> *mut AnyObject {
            let original = original_delegate();
            if original.is_null() {
                return std::ptr::null_mut();
            }
            unsafe {
                let responds: bool =
                    msg_send![original, respondsToSelector: selector];
                if responds {
                    original
                } else {
                    std::ptr::null_mut()
                }
            }
        }

        #[unsafe(method(application:openFiles:))]
        unsafe fn application_open_files(
            &self,
            _app: *mut NSApplication,
            paths: *mut NSArray<NSString>,
        ) {
            let Some(paths) = (unsafe { Retained::retain(paths.cast::<NSArray<NSString>>() ) })
            else {
                return;
            };
            for index in 0..paths.count() {
                let path = paths.objectAtIndex(index);
                log::debug!("odoc (delegate): queued {:?}", path.to_string());
                queue_open_doc(PathBuf::from(path.to_string()));
            }
        }
    }
);

impl AppDelegateProxy {
    /// Construct the proxy holding the original delegate as ivars.
    fn new(
        mtm: objc2_foundation::MainThreadMarker,
        original: Retained<AnyObject>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(original);
        unsafe { msg_send![super(this), init] }
    }
}

/// Wrap the current NSApp delegate in the open-files proxy.
/// Safe to call every frame: does nothing once installed (or if NSApp
/// isn't up yet).
pub fn install_delegate_proxy() {
    unsafe {
        let Some(mtm) = objc2_foundation::MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        // Only install once.
        if PROXY_INSTALLED.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let Some(original) = app.delegate() else {
            return;
        };
        let original_any: Retained<AnyObject> = Retained::cast_unchecked(original);
        {
            let mut guard = ORIGINAL_DELEGATE.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Retained::as_ptr(&original_any) as usize;
        }
        let proxy = AppDelegateProxy::new(mtm, original_any);
        let _: Retained<AnyObject> = msg_send![&app, setDelegate: &*proxy];
        PROXY_INSTALLED.store(true, std::sync::atomic::Ordering::SeqCst);
        // NSApp retains the proxy; keep our +1 alive so it can never drop.
        std::mem::forget(proxy);
    }
}

/// Queue file paths passed as launch arguments (cold start).
pub fn queue_launch_argument_paths() {
    for arg in std::env::args().skip(1) {
        let path = PathBuf::from(arg);
        if path.is_file() {
            queue_open_doc(path);
        }
    }
}
