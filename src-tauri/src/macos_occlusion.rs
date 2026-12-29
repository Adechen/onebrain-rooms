use std::sync::{mpsc, Mutex, OnceLock};

use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    runtime::{Object, Sel, BOOL, NO, YES},
    sel, sel_impl,
};
use tauri::Window;

/// Tells the page whether it is covered; read by `lib/windowCovered.ts`.
const COVERED_SCRIPT: &str = "document.documentElement.toggleAttribute('data-window-covered', COVERED); window.dispatchEvent(new Event('onebrain:window-covered'))";

/// `NSWindowOcclusionStateVisible`.
const OCCLUSION_STATE_VISIBLE: usize = 1 << 1;

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSWindowDidChangeOcclusionStateNotification: *mut Object;
}

/// Carries covered/uncovered from AppKit's callback to the page, in order. Each
/// change names its window, so one left over from a closed window cannot reach
/// the window rebuilt after it.
static COVERED: OnceLock<mpsc::Sender<(Window, bool)>> = OnceLock::new();

/// The window being watched.
static WATCHED: Mutex<Option<Window>> = Mutex::new(None);

/// Keep the page drawing while other windows cover OneBrain.
///
/// WebKit suspends a fully covered page and resumes it when it is uncovered.
/// Once, on macOS 26, the chat froze right after being uncovered: the page kept
/// running and sending messages, but nothing was drawn and clicks and scrolling
/// went unanswered until the app was restarted. The system log points to a
/// failed resume, but the freeze has not been reproduced, so that cause is
/// likely, not proven. Without occlusion detection a covered page is not
/// suspended, which avoids that resume. A minimized or hidden window is still
/// suspended as before.
///
/// The page is told when it is covered, so that it can pause its endless
/// animations, which WebKit would otherwise have stopped.
pub fn keep_drawing_when_covered(window: &Window) {
    let watched = window.clone();
    let result = window.with_webview(move |webview| {
        // SAFETY: `with_webview` runs on the main thread with a live WKWebView.
        if !unsafe { disable_occlusion_detection(webview.inner().cast()) } {
            eprintln!("This WebKit cannot turn off window occlusion detection");
        }
        // SAFETY: on the main thread, with the webview's live NSWindow.
        unsafe { watch_covered(webview.ns_window().cast(), watched) };
    });
    if let Err(error) = result {
        eprintln!("Could not reach the webview to keep it drawing: {error}");
    }
}

/// Returns false, changing nothing, on a WebKit without this private setting.
///
/// # Safety
/// `webview` must point to a live Objective-C object, on the main thread.
unsafe fn disable_occlusion_detection(webview: *mut Object) -> bool {
    let setter = sel!(_setWindowOcclusionDetectionEnabled:);
    let supported: BOOL = msg_send![webview, respondsToSelector: setter];
    if supported != YES {
        return false;
    }
    let _: () = msg_send![webview, _setWindowOcclusionDetectionEnabled: NO];
    true
}

/// Runs [`COVERED_SCRIPT`] in `window` whenever it is covered or uncovered,
/// instead of in the window watched before.
///
/// # Safety
/// `ns_window` must point to the live NSWindow of `window`, on the main thread.
unsafe fn watch_covered(ns_window: *mut Object, window: Window) {
    static OBSERVER: OnceLock<usize> = OnceLock::new();
    // One observer for the app's life; it watches one window at a time.
    let observer = *OBSERVER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<(Window, bool)>();
        let _ = COVERED.set(sender);
        // Not from AppKit's callback, which may run inside the event loop.
        std::thread::spawn(move || {
            for (window, covered) in receiver {
                // Does nothing when the window has been closed since.
                let _ = window.eval(&covered_script(covered));
            }
        });
        let mut class = ClassDecl::new("OneBrainOcclusionObserver", class!(NSObject))
            .expect("the observer class is declared once");
        class.add_method(
            sel!(occlusionChanged:),
            occlusion_changed as extern "C" fn(&Object, Sel, *mut Object),
        );
        let observer: *mut Object = msg_send![class.register(), new];
        observer as usize
    }) as *mut Object;
    let center: *mut Object = msg_send![class!(NSNotificationCenter), defaultCenter];
    let _: () = msg_send![center, removeObserver: observer];
    *WATCHED.lock().unwrap_or_else(|error| error.into_inner()) = Some(window);
    let _: () = msg_send![center,
        addObserver: observer
        selector: sel!(occlusionChanged:)
        name: NSWindowDidChangeOcclusionStateNotification
        object: ns_window];
}

extern "C" fn occlusion_changed(_: &Object, _: Sel, notification: *mut Object) {
    let state: usize = unsafe {
        let window: *mut Object = msg_send![notification, object];
        msg_send![window, occlusionState]
    };
    let watched = WATCHED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    if let (Some(sender), Some(window)) = (COVERED.get(), watched) {
        let _ = sender.send((window, state & OCCLUSION_STATE_VISIBLE == 0));
    }
}

fn covered_script(covered: bool) -> String {
    COVERED_SCRIPT.replace("COVERED", if covered { "true" } else { "false" })
}

#[cfg(test)]
mod tests {
    use objc::{class, runtime::Class};

    use super::*;

    /// A compatibility warning, not a check of our code: if this fails, this
    /// macOS dropped the private setting. The app still runs, but a covered
    /// page is suspended again.
    #[test]
    fn webkit_on_this_mac_has_the_setting() {
        let webview = Class::get("WKWebView").expect("WebKit is linked");
        let supported: BOOL = unsafe {
            msg_send![webview, instancesRespondToSelector: sel!(_setWindowOcclusionDetectionEnabled:)]
        };
        assert_eq!(supported, YES);
    }

    #[test]
    fn the_page_is_told_which_way_it_changed() {
        assert!(covered_script(true).contains("'data-window-covered', true)"));
        assert!(covered_script(false).contains("'data-window-covered', false)"));
    }

    #[test]
    fn a_webview_without_the_setting_is_left_alone() {
        unsafe {
            let object: *mut Object = msg_send![class!(NSObject), new];
            assert!(!disable_occlusion_detection(object));
            let _: () = msg_send![object, release];
        }
    }
}
