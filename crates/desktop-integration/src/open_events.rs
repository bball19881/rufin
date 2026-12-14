//! rufin:// links macOS opens in Rufin. They arrive as an Apple Event, which GTK before 4.25
//! drops for a scheme other than file (GTK commit 16a29079b3, "macos: Handle URLs in
//! GtkApplication"); GTK hands Finder's files to `GApplication::open` itself.

#![allow(unsafe_code)]

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSObject};

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

const INTERNET_EVENT: u32 = code(b"GURL");
const GET_URL: u32 = code(b"GURL");
const DIRECT_OBJECT: u32 = code(b"----");

type Open = Box<dyn Fn(String)>;

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and LinkHandler does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Open]
    struct LinkHandler;

    impl LinkHandler {
        #[unsafe(method(handleGetURL:withReplyEvent:))]
        fn handle_get_url(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // SAFETY: paramDescriptorForKeyword: takes an AEKeyword, a four-character code.
            let link: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            if let Some(address) = link.and_then(|link| link.stringValue()) {
                (self.ivars())(address.to_string());
            }
        }
    }
);

/// Hands the links macOS opens in Rufin to `open`, for as long as it is kept.
pub struct OpenLinks {
    _handler: Retained<LinkHandler>,
}

impl OpenLinks {
    pub fn install(open: impl Fn(String) + 'static) -> Self {
        let main_thread = MainThreadMarker::new().expect("GTK runs on the main thread");
        let handler = LinkHandler::alloc(main_thread).set_ivars(Box::new(open) as Open);
        // SAFETY: NSObject's init is always valid on a freshly allocated object.
        let handler: Retained<LinkHandler> = unsafe { msg_send![super(handler), init] };
        // SAFETY: the handler implements the selector with the signature the manager calls, and
        // this keeps the handler alive until it removes it.
        unsafe {
            let () = msg_send![
                &NSAppleEventManager::sharedAppleEventManager(),
                setEventHandler: &*handler,
                andSelector: sel!(handleGetURL:withReplyEvent:),
                forEventClass: INTERNET_EVENT,
                andEventID: GET_URL
            ];
        }
        Self { _handler: handler }
    }
}

impl Drop for OpenLinks {
    fn drop(&mut self) {
        // SAFETY: removes the handler `install` set.
        unsafe {
            let () = msg_send![
                &NSAppleEventManager::sharedAppleEventManager(),
                removeEventHandlerForEventClass: INTERNET_EVENT,
                andEventID: GET_URL
            ];
        }
    }
}
