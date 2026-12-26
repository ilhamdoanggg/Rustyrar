//! macOS Finder "open document" and custom URL scheme (`rustyrar://`) handling.
//!
//! winit 0.30 registers its own `NSApplicationDelegate` and panics if that
//! delegate is replaced. So we attach `application:openURLs:` directly onto
//! winit's existing delegate class instead of calling `setDelegate`.
//! `update()` drains the queue and executes pending actions on the UI thread.

use rustyrar_core::ExtractTarget;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use objc2::ffi::{class_replaceMethod, object_getClass};
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSURL};

pub enum MacOsAction {
    OpenArchive(PathBuf),
    Extract {
        archive: PathBuf,
        target: ExtractTarget,
    },
    Create {
        output: PathBuf,
        inputs: Vec<PathBuf>,
    },
}

/// Actions that Finder or the Finder Sync Extension asked us to run.
static PENDING: Mutex<Vec<MacOsAction>> = Mutex::new(Vec::new());

/// Returns the pending actions and clears the queue.
pub fn take_actions() -> Vec<MacOsAction> {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *guard)
}

pub fn parse_custom_url(raw: &str) -> Option<MacOsAction> {
    let rest = raw.strip_prefix("rustyrar://")?;
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut params: Vec<(String, String)> = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        params.push((percent_decode(k), percent_decode(v)));
    }
    match action.trim_end_matches('/') {
        "open" => {
            let p = params.iter().find(|(k, _)| k == "path")?.1.clone();
            Some(MacOsAction::OpenArchive(PathBuf::from(p)))
        }
        "extract" => {
            let p = params.iter().find(|(k, _)| k == "path")?.1.clone();
            let mode = params
                .iter()
                .find(|(k, _)| k == "mode")
                .map(|(_, v)| v.as_str())
                .unwrap_or("here");
            let target = if mode == "to-folder" {
                ExtractTarget::ToFolder
            } else {
                ExtractTarget::Here
            };
            Some(MacOsAction::Extract {
                archive: PathBuf::from(p),
                target,
            })
        }
        "create" => {
            let output = params.iter().find(|(k, _)| k == "output")?.1.clone();
            let inputs: Vec<PathBuf> = params
                .iter()
                .filter(|(k, _)| k == "input")
                .map(|(_, v)| PathBuf::from(v))
                .collect();
            if inputs.is_empty() {
                return None;
            }
            Some(MacOsAction::Create {
                output: PathBuf::from(output),
                inputs,
            })
        }
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

extern "C" fn application_open_urls(
    _this: *mut AnyObject,
    _cmd: Sel,
    _application: *mut NSApplication,
    urls: *mut NSArray<NSURL>,
) {
    if urls.is_null() {
        return;
    }
    let urls = unsafe { &*urls };
    let mut collected: Vec<MacOsAction> = Vec::new();
    for url in urls.iter() {
        if url.isFileURL() {
            if let Some(path) = url.path() {
                collected.push(MacOsAction::OpenArchive(PathBuf::from(path.to_string())));
            }
        } else if let Some(abs) = url.absoluteString() {
            let s = abs.to_string();
            if let Some(action) = parse_custom_url(&s) {
                collected.push(action);
            }
        }
    }
    if collected.is_empty() {
        return;
    }
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    guard.extend(collected);
}

/// Hooks `application:openURLs:` onto winit's existing `NSApplicationDelegate`
/// class without replacing the delegate instance.
pub fn install() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        return;
    };
    INSTALLED.get_or_init(|| unsafe {
        let delegate_ptr = objc2::runtime::ProtocolObject::as_ref(&*delegate)
            as *const _ as *const AnyObject;
        let cls = object_getClass(delegate_ptr) as *mut objc2::runtime::AnyClass;
        if cls.is_null() {
            return;
        }
        let imp: Imp = std::mem::transmute(
            application_open_urls
                as extern "C" fn(*mut AnyObject, Sel, *mut NSApplication, *mut NSArray<NSURL>),
        );
        class_replaceMethod(cls, sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
    });
}
