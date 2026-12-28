use std::{cell::Cell, rc::Rc};

use async_channel::Sender;
use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, ProtocolObject},
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime,
};
use serde_json::Value;

use crate::model::{BrowserEvent, Event};

/// The script and its message handler share this isolated content world, so the
/// site's own JavaScript cannot observe or replace the sentinel.
const WORLD: &str = "Music Window Offline";
const HANDLER: &str = "musicOffline";

pub(super) struct HandlerState {
    sender: Sender<BrowserEvent>,
    generation: Rc<Cell<u64>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = HandlerState]
    pub(super) struct OfflineHandler;

    unsafe impl NSObjectProtocol for OfflineHandler {}

    unsafe impl WKScriptMessageHandler for OfflineHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            if let Ok(body) = body.downcast::<NSString>()
                && let Ok(value) = serde_json::from_str::<Value>(&body.to_string())
                && let Some(offline) = value.get("offline").and_then(Value::as_bool)
            {
                let state = self.ivars();
                let _ = state.sender.try_send(BrowserEvent {
                    generation: state.generation.get(),
                    event: Event::OfflinePage(offline),
                });
            }
        }
    }
);

pub(super) fn install(
    mtm: MainThreadMarker,
    controller: &WKUserContentController,
    origin: &str,
    sender: Sender<BrowserEvent>,
    generation: Rc<Cell<u64>>,
) -> Retained<OfflineHandler> {
    let handler = mtm
        .alloc::<OfflineHandler>()
        .set_ivars(HandlerState { sender, generation });
    let handler: Retained<OfflineHandler> = unsafe { msg_send![super(handler), init] };
    let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm) };
    unsafe {
        controller.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*handler),
            &world,
            &NSString::from_str(HANDLER),
        );
        let origin = serde_json::to_string(origin).unwrap_or_else(|_| "\"\"".into());
        let source =
            NSString::from_str(&include_str!("../offline.js").replace("__ORIGIN__", &origin));
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            mtm.alloc(),
            &source,
            WKUserScriptInjectionTime::AtDocumentEnd,
            true,
            &world,
        );
        controller.addUserScript(&script);
    }
    handler
}
