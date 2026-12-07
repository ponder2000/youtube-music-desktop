use async_channel::Sender;
use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, ProtocolObject},
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView,
};
use serde_json::Value;

use crate::lyrics::{Line, Track};

/// The script and its message handler share this isolated content world, so the
/// panel's globals stay out of the page's JavaScript.
const WORLD: &str = "Music Window Lyrics";
const HANDLER: &str = "musicLyrics";

pub enum Message {
    State(Track),
    Visibility(bool),
    Rendered(usize),
}

impl Message {
    fn parse(body: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(body).ok()?;
        match value.get("type")?.as_str()? {
            "state" => Some(Self::State(Track {
                title: text(&value, "title"),
                artist: text(&value, "artist"),
                album: text(&value, "album"),
                duration: value.get("duration")?.as_f64()?,
            })),
            "visibility" => Some(Self::Visibility(value.get("visible")?.as_bool()?)),
            "rendered" => Some(Self::Rendered(
                usize::try_from(value.get("count")?.as_u64()?).ok()?,
            )),
            _ => None,
        }
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<Message>]
    pub(super) struct LyricsHandler;

    unsafe impl NSObjectProtocol for LyricsHandler {}

    unsafe impl WKScriptMessageHandler for LyricsHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            if let Ok(body) = body.downcast::<NSString>()
                && let Some(message) = Message::parse(&body.to_string())
            {
                let _ = self.ivars().try_send(message);
            }
        }
    }
);

pub(super) fn install(
    mtm: MainThreadMarker,
    controller: &WKUserContentController,
    sender: Sender<Message>,
) -> Retained<LyricsHandler> {
    let handler = mtm.alloc::<LyricsHandler>().set_ivars(sender);
    let handler: Retained<LyricsHandler> = unsafe { msg_send![super(handler), init] };
    let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm) };
    unsafe {
        controller.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*handler),
            &world,
            &NSString::from_str(HANDLER),
        );
        let source = NSString::from_str(include_str!("../lyrics.js"));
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

pub(super) fn toggle(view: &WKWebView) {
    evaluate(view, "window.__musicWindowLyrics?.toggle()");
}

pub(super) fn show(view: &WKWebView, lines: &[Line], note: &str) {
    let payload = serde_json::json!({
        "lines": lines.iter().map(|line| serde_json::json!({ "at": line.at, "text": line.text })).collect::<Vec<_>>(),
        "note": note,
    });
    evaluate(
        view,
        &format!("window.__musicWindowLyrics?.show({payload})"),
    );
}

fn evaluate(view: &WKWebView, java_script: &str) {
    let mtm = MainThreadMarker::new().expect("WebKit evaluation is main-thread only");
    let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm) };
    unsafe {
        view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(java_script),
            None,
            &world,
            None,
        );
    }
}
