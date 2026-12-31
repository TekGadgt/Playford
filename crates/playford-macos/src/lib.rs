//! The files macOS asks Playford to open: a score double-clicked in the Finder,
//! dropped on the Dock icon, or chosen with Open With.
//!
//! macOS doesn't start the program with the file as an argument: it sends the
//! running app an "open documents" Apple event, which the window library
//! (winit, under egui) doesn't take. This crate takes it, with a handler put in
//! as the app finishes launching (when Apple says to, after the system's own),
//! and passes the paths on.
//!
//! It is the workspace's only crate allowed `unsafe`, for the Objective-C calls;
//! each use says why it holds. On other systems it does nothing.
//!
//! ```no_run
//! let opened = playford_macos::listen(); // before the event loop starts
//! // ... once the window is up:
//! playford_macos::set_waker(|| { /* ask for a repaint */ });
//! for path in opened.try_iter() {
//!     println!("open {}", path.display());
//! }
//! ```

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

/// Where the handler sends paths.
static SENDER: OnceLock<Mutex<Sender<PathBuf>>> = OnceLock::new();
/// Called after each path is sent, so the app looks at once.
type Waker = Box<dyn Fn() + Send>;
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// Starts listening, and returns where the paths will come. Call it once, on
/// the main thread, before the event loop starts, so the files a launch was
/// asked to open are not missed; they wait in the channel until read. A later
/// call returns a channel that never receives, as does a call off the main
/// thread or on another system.
pub fn listen() -> Receiver<PathBuf> {
    let (tx, rx) = channel();
    if SENDER.set(Mutex::new(tx)).is_ok() {
        mac::install();
    }
    rx
}

/// Sets what to call when a path arrives (an egui context's `request_repaint`,
/// say), as the app may be idle and not looking.
pub fn set_waker(wake: impl Fn() + Send + 'static) {
    if let Ok(mut w) = WAKER.lock() {
        *w = Some(Box::new(wake));
    }
}

/// Hands a path to the app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn send(path: PathBuf) {
    if let Some(Ok(tx)) = SENDER.get().map(Mutex::lock) {
        let _ = tx.send(path);
    }
    if let Ok(w) = WAKER.lock()
        && let Some(wake) = w.as_ref()
    {
        wake();
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    pub fn install() {}
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter,
        NSObject, NSObjectProtocol, NSString,
    };

    /// Four-character codes from the Apple Event Manager's headers.
    const fn code(c: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*c)
    }
    const CORE_EVENT_CLASS: u32 = code(b"aevt");
    const OPEN_DOCUMENTS: u32 = code(b"odoc");
    const DIRECT_OBJECT: u32 = code(b"----");

    define_class!(
        // SAFETY: NSObject has no rules for subclasses, and this class has no
        // `Drop`. It is used only on the main thread, where AppKit sends both
        // the notification and the Apple event.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PlayfordOpenDocuments"]
        struct Handler;

        impl Handler {
            /// The app is about to finish launching: AppKit has put in its
            /// own handlers, so ours now replaces its handler for opening.
            #[unsafe(method(willFinishLaunching:))]
            fn will_finish_launching(&self, _note: &NSNotification) {
                let manager = NSAppleEventManager::sharedAppleEventManager();
                let target: &AnyObject = self.as_ref();
                // SAFETY: `target` is this object, which is never freed (see
                // `install`), and it has the method the selector names, with
                // the signature the manager calls: two event descriptors. The
                // method's own signature takes an object, a selector and two
                // four-character codes (`AEEventClass`, `AEEventID`: `u32`).
                unsafe {
                    let _: () = msg_send![
                        &*manager,
                        setEventHandler: target,
                        andSelector: sel!(openDocuments:withReply:),
                        forEventClass: CORE_EVENT_CLASS,
                        andEventID: OPEN_DOCUMENTS,
                    ];
                }
            }

            /// The "open documents" event: its direct object is a list of
            /// file URLs, or a single one.
            #[unsafe(method(openDocuments:withReply:))]
            fn open_documents(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                for path in paths(event) {
                    super::send(path);
                }
            }
        }

        // SAFETY: NSObject's protocol has no rules beyond being an NSObject.
        unsafe impl NSObjectProtocol for Handler {}
    );

    /// The files an "open documents" event names.
    fn paths(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
        // SAFETY: `paramDescriptorForKeyword:` takes a four-character code
        // (`AEKeyword`: `u32`) and returns a descriptor or nil.
        let list: Option<Retained<NSAppleEventDescriptor>> =
            unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
        let Some(list) = list else {
            return Vec::new();
        };
        let items: Vec<Retained<NSAppleEventDescriptor>> = match list.numberOfItems() {
            n if n > 0 => (1..=n).filter_map(|i| list.descriptorAtIndex(i)).collect(),
            _ => vec![list],
        };
        items
            .iter()
            .filter_map(|d| d.fileURLValue())
            .filter_map(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .collect()
    }

    /// Makes the handler and asks to hear when launching is nearly done.
    pub fn install() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        // SAFETY: `init` is NSObject's initializer, called once on a freshly
        // allocated object of a class with no instance variables.
        let handler: Retained<Handler> = unsafe { msg_send![Handler::alloc(mtm), init] };
        let center = NSNotificationCenter::defaultCenter();
        let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
        // SAFETY: the handler has the method the selector names, taking the
        // notification, and lives for the rest of the program (forgotten
        // below), so the center never calls a freed object.
        unsafe {
            center.addObserver_selector_name_object(
                &handler,
                sel!(willFinishLaunching:),
                Some(&name),
                None,
            );
        }
        // Neither the notification center nor the Apple Event Manager keeps the
        // handler alive, and it is needed until the program ends.
        std::mem::forget(handler);
    }
}
