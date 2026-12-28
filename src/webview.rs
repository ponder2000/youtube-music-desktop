use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use async_channel::Sender;
use block2::{DynBlock, RcBlock};
use gpui_kit::{App, AppContext, Entity, Window};
use gpui_webview::WebView;
use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{NSObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{NSColor, NSWindow};
use objc2_foundation::{
    MainThreadMarker, NSBundle, NSDate, NSError, NSHTTPURLResponse, NSObjectProtocol, NSSet,
    NSString, NSURL, NSURLErrorCancelled as URL_ERROR_CANCELLED,
    NSURLErrorCannotConnectToHost as URL_ERROR_UNREACHABLE,
    NSURLErrorCannotFindHost as URL_ERROR_NO_HOST, NSURLErrorDomain, NSURLErrorFailingURLErrorKey,
    NSURLErrorNotConnectedToInternet as URL_ERROR_OFFLINE, NSURLErrorTimedOut as URL_ERROR_TIMEOUT,
    NSURLRequest, NSUUID, ns_string,
};
use objc2_web_kit::{
    WKContentWorld, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKNavigationType,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeMemoryCache,
    WKWebsiteDataTypeOfflineWebApplicationCache,
};
use url::Url;
use wry::{NewWindowResponse, WebViewBuilder, WebViewBuilderExtMacos, WebViewExtMacOS};

use crate::model::{BrowserEvent, Decision, Event, Failure, NavigationId, NavigationKind, Policy};

pub mod lyrics;
mod offline;
mod sign_in_trace;
pub use sign_in_trace::AccountTrace;
use sign_in_trace::SignInTrace;

pub struct Browser {
    entity: Entity<WebView>,
    native: Retained<WKWebView>,
    // WKWebView's navigationDelegate property is weak.
    delegate: Retained<NavigationDelegate>,
    _lyrics: Option<Retained<lyrics::LyricsHandler>>,
    _offline: Option<Retained<offline::OfflineHandler>>,
}

fn safari_product_tokens() -> Retained<NSString> {
    let version = NSBundle::bundleWithPath(ns_string!("/Applications/Safari.app"))
        .and_then(|bundle| {
            bundle.objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))
        })
        .and_then(|version| version.downcast::<NSString>().ok())
        .map(|version| version.to_string())
        .filter(|version| {
            version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        });
    // Safari's frozen compatibility token is not its installed version or build number.
    let tokens = version.map_or_else(
        || "Safari/605.1.15".into(),
        |version| format!("Version/{version} Safari/605.1.15"),
    );
    NSString::from_str(&tokens)
}

pub async fn delete_profile(profile: [u8; 16]) -> bool {
    let mtm = MainThreadMarker::new().expect("website data is managed on the main thread");
    let (send, receive) = async_channel::bounded(1);
    let done = RcBlock::new(move |error: *mut NSError| {
        let _ = send.try_send(error.is_null());
    });
    unsafe {
        WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(
            &NSUUID::from_bytes(profile),
            &done,
            mtm,
        );
    }
    receive.recv().await.unwrap_or(false)
}

impl Browser {
    pub fn build(
        window: &mut Window,
        cx: &mut App,
        profile: Option<[u8; 16]>,
        policy: Policy,
        trace_sign_in: AccountTrace,
        lyrics_messages: Sender<lyrics::Message>,
        sender: Sender<BrowserEvent>,
    ) -> Result<Self, String> {
        if trace_sign_in == AccountTrace::Isolated && profile.is_some() {
            return Err("Sign-in tracing requires an isolated profile".into());
        }
        let mtm = MainThreadMarker::new().ok_or("WebKit requires the main thread")?;
        let style_scrollbars = profile.is_some();
        let mut lyrics_handler = None;
        let mut offline_handler = None;
        let generation = Rc::new(Cell::new(0));
        let config = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            let store = match profile {
                Some(identifier) => {
                    WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(identifier), mtm)
                }
                None => WKWebsiteDataStore::nonPersistentDataStore(mtm),
            };
            config.setWebsiteDataStore(&store);
            config.setApplicationNameForUserAgent(Some(&safari_product_tokens()));
            if style_scrollbars {
                let origin = policy.home().origin().ascii_serialization();
                // Hiding only the WebKit pseudo-element can leave a native scrollbar gutter.
                // WebKit rubber-bands the page past its ends unless overscroll is suppressed.
                let source = NSString::from_str(&format!(
                    r#"(() => {{
                        if (location.origin !== "{origin}") return;
                        const sheet = new CSSStyleSheet();
                        sheet.replaceSync(`:root, * {{ scrollbar-width: none !important; overscroll-behavior: none !important; }}
                            *::-webkit-scrollbar {{ display: none !important; }}`);
                        document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
                    }})();"#
                ));
                let world =
                    WKContentWorld::worldWithName(ns_string!("Music Window Appearance"), mtm);
                let script =
                    WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        mtm.alloc(),
                        &source,
                        WKUserScriptInjectionTime::AtDocumentStart,
                        true,
                        &world,
                    );
                let controller = config.userContentController();
                controller.addUserScript(&script);
                lyrics_handler = Some(lyrics::install(mtm, &controller, lyrics_messages));
                offline_handler = Some(offline::install(
                    mtm,
                    &controller,
                    &policy.home().origin().ascii_serialization(),
                    sender.clone(),
                    Rc::clone(&generation),
                ));
            }
            config
        };
        #[cfg(feature = "fixture")]
        let fixture = policy.home().scheme() == "http";
        let delegate = NavigationDelegate::new(mtm, policy, trace_sign_in, sender, generation);
        let popup_delegate = delegate.clone();
        let builder = WebViewBuilder::new()
            .with_autoplay(false)
            .with_webview_configuration(config)
            .with_focused(false)
            .with_new_window_req_handler(move |_, _| {
                popup_delegate.send(Event::PopupBlocked { user_link: false });
                NewWindowResponse::Deny
            });
        let view =
            WebView::build(builder, window, cx).map_err(|_| "Could not attach the WebKit view")?;
        let native = view.raw().webview().into_super();
        native.setAlphaValue(0.);
        unsafe {
            native.setUnderPageBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.09, 0.094, 0.125, 1.,
            )));
        }
        native.setWantsLayer(true);
        if let Some(layer) = native.layer() {
            layer.setCornerRadius(15.);
            layer.setMasksToBounds(true);
        }
        unsafe {
            let store = native.configuration().websiteDataStore();
            let valid_store = match profile {
                Some(expected) => {
                    store.isPersistent()
                        && store.respondsToSelector(sel!(identifier))
                        && store
                            .identifier()
                            .is_some_and(|uuid| uuid.as_bytes() == expected)
                }
                None => !store.isPersistent(),
            };
            if !valid_store {
                return Err("WebKit did not use the requested website data store".into());
            }
            if view.raw().manager().userScripts().count() != usize::from(style_scrollbars) * 3 {
                return Err("WebKit unexpectedly contains user scripts".into());
            }
            #[cfg(feature = "fixture")]
            if fixture {
                // Let the loopback page reach our popup policy without a physical mouse click.
                native
                    .configuration()
                    .preferences()
                    .setJavaScriptCanOpenWindowsAutomatically(true);
            }
        }

        unsafe { native.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        Ok(Self {
            entity: cx.new(|_| view),
            native,
            delegate,
            _lyrics: lyrics_handler,
            _offline: offline_handler,
        })
    }

    pub fn clear_cache(&self) -> async_channel::Receiver<()> {
        let (send, receive) = async_channel::bounded(1);
        let done = RcBlock::new(move || {
            let _ = send.try_send(());
        });
        unsafe {
            let types = NSSet::from_slice(&[
                WKWebsiteDataTypeDiskCache,
                WKWebsiteDataTypeMemoryCache,
                WKWebsiteDataTypeFetchCache,
                WKWebsiteDataTypeOfflineWebApplicationCache,
            ]);
            self.native
                .configuration()
                .websiteDataStore()
                .removeDataOfTypes_modifiedSince_completionHandler(
                    &types,
                    &NSDate::distantPast(),
                    &done,
                );
        }
        receive
    }

    #[cfg(feature = "fixture")]
    pub fn fixture_media_state(&self) {
        use objc2_web_kit::WKMediaPlaybackState;

        let done = RcBlock::new(|state| {
            let status = match state {
                WKMediaPlaybackState::Playing => "playing",
                WKMediaPlaybackState::Paused => "paused",
                _ => "inactive",
            };
            println!("webview media {status}");
        });
        unsafe {
            self.native
                .requestMediaPlaybackStateWithCompletionHandler(&done)
        };
    }

    pub fn has_music_home_title(&self) -> bool {
        unsafe { self.native.title() }
            .is_some_and(|title| title.isEqualToString(ns_string!("YouTube Music")))
    }

    pub fn entity(&self) -> Entity<WebView> {
        self.entity.clone()
    }

    pub fn load(&self, url: &Url) -> Option<NavigationId> {
        let url = NSURL::URLWithString(&NSString::from_str(url.as_str()))?;
        self.navigate(|| unsafe { self.native.loadRequest(&NSURLRequest::requestWithURL(&url)) })
    }

    pub fn reload(&self) -> Option<NavigationId> {
        self.navigate(|| unsafe { self.native.reload() })
    }

    pub fn back(&self) -> Option<NavigationId> {
        self.navigate(|| unsafe { self.native.goBack() })
    }

    pub fn forward(&self) -> Option<NavigationId> {
        self.navigate(|| unsafe { self.native.goForward() })
    }

    fn navigate(
        &self,
        start: impl FnOnce() -> Option<Retained<WKNavigation>>,
    ) -> Option<NavigationId> {
        let generation = &self.delegate.ivars().generation;
        let previous = generation.get();
        generation.set(previous + 1);
        if let Some(navigation) = start() {
            Some(self.delegate.track(&navigation, None))
        } else {
            generation.set(previous);
            None
        }
    }

    pub fn generation(&self) -> u64 {
        self.delegate.ivars().generation.get()
    }

    pub fn current_url(&self) -> Option<Url> {
        current_url(&self.native)
    }

    pub fn set_hidden(&self, hidden: bool) {
        self.native.setHidden(hidden);
    }

    pub fn toggle_lyrics(&self) {
        lyrics::toggle(&self.native);
    }

    pub fn show_lyrics(&self, lines: &[crate::lyrics::Line], note: &str) {
        lyrics::show(&self.native, lines, note);
    }

    pub fn set_document_visible(&self, visible: bool) {
        self.native.setAlphaValue(if visible { 1. } else { 0. });
    }

    pub fn is_hidden(&self) -> bool {
        self.native.isHidden()
    }

    pub fn unsupported_page(&self, policy: &Policy) -> Option<Url> {
        let url = self.current_url().filter(|url| policy.is_site(url))?;
        // shortcut: recognize the current rejection document by its title; revisit if YouTube changes it.
        unsafe { self.native.title() }.filter(|title| {
            title.isEqualToString(ns_string!("Your browser is deprecated, please upgrade."))
                || title.isEqualToString(ns_string!("Your browser is deprecated. Please upgrade."))
        })?;
        Some(url)
    }

    pub fn focus(&self) {
        if let Some(window) = self.native_window() {
            window.makeFirstResponder(Some(&self.native));
        }
    }

    pub fn native_window(&self) -> Option<Retained<NSWindow>> {
        self.native.window()
    }

    pub fn attached(&self) -> bool {
        let Some(window) = self.native_window() else {
            return false;
        };
        let Some(parent) = (unsafe { self.native.superview() }) else {
            return false;
        };
        let frame = self.native.frame();
        let bounds = parent.bounds();
        window.isVisible()
            && !window.isMiniaturized()
            && !self.native.isHiddenOrHasHiddenAncestor()
            && frame.size.width > 0.
            && frame.size.height > 0.
            // GPUI can round the child frame outward by up to one point.
            && frame.origin.x >= bounds.origin.x - 1.
            && frame.origin.y >= bounds.origin.y - 1.
            && frame.origin.x + frame.size.width <= bounds.origin.x + bounds.size.width + 1.
            && frame.origin.y + frame.size.height <= bounds.origin.y + bounds.size.height + 1.
    }
}

struct TrackedNavigation {
    navigation: Weak<WKNavigation>,
    id: NavigationId,
    provisional: bool,
}

#[derive(Default)]
struct Navigations {
    next_id: NavigationId,
    by_address: HashMap<usize, TrackedNavigation>,
}

struct DelegateState {
    policy: Policy,
    signing_in: Cell<bool>,
    sign_in_trace: SignInTrace,
    sender: Sender<BrowserEvent>,
    generation: Rc<Cell<u64>>,
    navigations: RefCell<Navigations>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateState]
    struct NavigationDelegate;

    unsafe impl NSObjectProtocol for NavigationDelegate {}

    unsafe impl WKNavigationDelegate for NavigationDelegate {
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn started(&self, _: &WKWebView, navigation: Option<&WKNavigation>) {
            if let Some(navigation) = navigation {
                self.send(Event::Started(self.track(navigation, Some(true))));
            }
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, view: &WKWebView, navigation: Option<&WKNavigation>) {
            if let Some(navigation) = navigation {
                let id = self.track(navigation, Some(false));
                let url = current_url(view);
                let state = self.ivars();
                if let Some(url) = &url {
                    if url.host_str() == Some("accounts.google.com") {
                        state.signing_in.set(true);
                    } else if state.policy.is_site(url)
                        && !matches!(url.path(), "/signin" | "/signin/")
                    {
                        state.signing_in.set(false);
                    }
                }
                self.ivars()
                    .sign_in_trace
                    .committed(&self.ivars().policy, url.as_ref());
                self.send(Event::Committed(id, url));
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _: &WKWebView, navigation: Option<&WKNavigation>) {
            if let Some(navigation) = navigation {
                self.send(Event::Finished(self.track(navigation, Some(false))));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_provisional(
            &self,
            _: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(navigation, error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed_committed(
            &self,
            _: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(navigation, error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _: &WKWebView) {
            self.ivars().signing_in.set(false);
            for entry in self
                .ivars()
                .navigations
                .borrow_mut()
                .by_address
                .values_mut()
            {
                entry.provisional = false;
            }
            self.send(Event::Terminated);
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn action_policy(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            answer: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let target = unsafe { action.targetFrame() };
            let main_source = unsafe {
                action
                    .sourceFrame()
                    .is_some_and(|frame| frame.isMainFrame())
            };
            let link = main_source
                && unsafe { action.navigationType() == WKNavigationType::LinkActivated };
            let (kind, report_block) = match target {
                None => (NavigationKind::Popup, false),
                Some(frame) if unsafe { frame.isMainFrame() } => (
                    NavigationKind::MainFrame {
                        user_link: link && !self.has_provisional_navigation(),
                    },
                    true,
                ),
                Some(_) => (NavigationKind::Subframe, false),
            };
            let url = unsafe { action.request().URL() }
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let download = unsafe { action.shouldPerformDownload() };
            let normal = match url.as_deref() {
                Some(url) if !download => {
                    self.ivars()
                        .policy
                        .decide_in_sign_in(url, kind, self.ivars().signing_in.get())
                }
                _ => Decision::Block,
            };
            let decision = self.ivars().sign_in_trace.check(
                if download {
                    "action-download"
                } else {
                    "action"
                },
                kind,
                url.as_deref(),
                normal,
                !download,
            );
            let webkit_policy = match decision {
                _ if kind == NavigationKind::Popup => {
                    self.send(Event::PopupBlocked { user_link: link });
                    WKNavigationActionPolicy::Cancel
                }
                Decision::Allow => WKNavigationActionPolicy::Allow,
                Decision::OpenExternal(url)
                    if matches!(kind, NavigationKind::MainFrame { user_link: true }) =>
                {
                    self.send(Event::External(url));
                    WKNavigationActionPolicy::Cancel
                }
                _ => {
                    if report_block {
                        self.send(Event::Blocked);
                    }
                    WKNavigationActionPolicy::Cancel
                }
            };
            answer.call((webkit_policy,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn response_policy(
            &self,
            _: &WKWebView,
            navigation_response: &WKNavigationResponse,
            answer: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let response = unsafe { navigation_response.response() };
            let http = response.downcast_ref::<NSHTTPURLResponse>();
            let attachment = http
                .and_then(|response| {
                    response.valueForHTTPHeaderField(ns_string!("Content-Disposition"))
                })
                .is_some_and(|header| {
                    header
                        .to_string()
                        .split(';')
                        .next()
                        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
                });
            let main = unsafe { navigation_response.isForMainFrame() };
            if main
                && let Some(status) =
                    http.and_then(|response| u16::try_from(response.statusCode()).ok())
            {
                self.send(Event::ResponseStatus(status));
            }
            let showable = unsafe { navigation_response.canShowMIMEType() };
            let decision = if main {
                let url = response
                    .URL()
                    .and_then(|url| url.absoluteString())
                    .map(|url| url.to_string());
                let kind = NavigationKind::MainFrame { user_link: false };
                let safe = !attachment && showable;
                let normal = if safe {
                    url.as_deref().map_or(Decision::Block, |url| {
                        self.ivars().policy.decide_in_sign_in(
                            url,
                            kind,
                            self.ivars().signing_in.get(),
                        )
                    })
                } else {
                    Decision::Block
                };
                let stage = if attachment {
                    "response-attachment"
                } else if !showable {
                    "response-unshowable"
                } else {
                    "response"
                };
                self.ivars()
                    .sign_in_trace
                    .check(stage, kind, url.as_deref(), normal, safe)
            } else {
                Decision::Allow
            };
            let policy = if decision == Decision::Allow && !attachment && showable {
                WKNavigationResponsePolicy::Allow
            } else {
                if main {
                    self.send(Event::Blocked);
                }
                WKNavigationResponsePolicy::Cancel
            };
            answer.call((policy,));
        }
    }
);

impl NavigationDelegate {
    fn new(
        mtm: MainThreadMarker,
        policy: Policy,
        trace_sign_in: AccountTrace,
        sender: Sender<BrowserEvent>,
        generation: Rc<Cell<u64>>,
    ) -> Retained<Self> {
        let delegate = mtm.alloc::<Self>().set_ivars(DelegateState {
            policy,
            signing_in: Cell::new(false),
            sign_in_trace: SignInTrace::new(trace_sign_in),
            sender,
            generation,
            navigations: RefCell::default(),
        });
        unsafe { msg_send![super(delegate), init] }
    }

    fn send(&self, event: Event) {
        let state = self.ivars();
        let _ = state.sender.try_send(BrowserEvent {
            generation: state.generation.get(),
            event,
        });
    }

    fn track(&self, navigation: &WKNavigation, provisional: Option<bool>) -> NavigationId {
        // Rust events can outlive WKNavigation, whose address WebKit can then reuse.
        let address = std::ptr::from_ref(navigation).addr();
        let mut state = self.ivars().navigations.borrow_mut();
        state
            .by_address
            .retain(|_, entry| entry.navigation.load().is_some());
        if let Some(entry) = state.by_address.get_mut(&address) {
            if let Some(provisional) = provisional {
                entry.provisional = provisional;
            }
            return entry.id;
        }
        state.next_id += 1;
        let id = state.next_id;
        state.by_address.insert(
            address,
            TrackedNavigation {
                navigation: Weak::new(navigation),
                id,
                provisional: provisional.unwrap_or(false),
            },
        );
        id
    }

    fn has_provisional_navigation(&self) -> bool {
        // Redirects can inherit LinkActivated from the original click.
        self.ivars()
            .navigations
            .borrow()
            .by_address
            .values()
            .any(|entry| entry.provisional && entry.navigation.load().is_some())
    }

    fn failed(&self, navigation: Option<&WKNavigation>, error: &NSError) {
        let failure = failure_kind(error);
        self.ivars().sign_in_trace.failure(failure, error.code());
        if let Some(navigation) = navigation {
            self.send(Event::Failed(
                self.track(navigation, Some(false)),
                failure,
                failing_url(error),
            ));
        }
    }
}

fn current_url(view: &WKWebView) -> Option<Url> {
    unsafe { view.URL() }.as_deref().and_then(parse_url)
}

fn parse_url(url: &NSURL) -> Option<Url> {
    Url::parse(&url.absoluteString()?.to_string()).ok()
}

fn failure_kind(error: &NSError) -> Failure {
    let domain = error.domain();
    // WebKit reports cancelling a provisional navigation in the policy delegate as code 102.
    if error.code() == 102 && domain.isEqualToString(ns_string!("WebKitErrorDomain")) {
        return Failure::Cancelled;
    }
    if domain.isEqualToString(unsafe { NSURLErrorDomain }) {
        match error.code() {
            URL_ERROR_CANCELLED => return Failure::Cancelled,
            // No route, no DNS, host unreachable or a timeout mean "try again when
            // the network is back". A dropped link stays a page failure.
            URL_ERROR_OFFLINE | URL_ERROR_NO_HOST | URL_ERROR_UNREACHABLE | URL_ERROR_TIMEOUT => {
                return Failure::Offline;
            }
            _ => {}
        }
    }
    Failure::Navigation
}

fn failing_url(error: &NSError) -> Option<Url> {
    let info = error.userInfo();
    if let Some(url) = info
        .objectForKey(unsafe { NSURLErrorFailingURLErrorKey })
        .and_then(|value| value.downcast::<NSURL>().ok())
        .and_then(|url| parse_url(&url))
    {
        return Some(url);
    }
    let url = info
        .objectForKey(ns_string!("NSErrorFailingURLStringKey"))?
        .downcast::<NSString>()
        .ok()?;
    Url::parse(&url.to_string()).ok()
}

#[cfg(test)]
mod tests {
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSDictionary;

    use super::*;

    #[test]
    fn native_failure_uses_the_error_domain_and_its_own_url() {
        let failing = ns_string!("https://music.youtube.com/watch?v=fixture");
        let url = NSURL::URLWithString(failing).unwrap();
        let offline = unsafe {
            let info =
                NSDictionary::<_, AnyObject>::from_slices(&[NSURLErrorFailingURLErrorKey], &[&url]);
            NSError::errorWithDomain_code_userInfo(NSURLErrorDomain, URL_ERROR_OFFLINE, Some(&info))
        };
        assert_eq!(failure_kind(&offline), Failure::Offline);
        assert_eq!(failing_url(&offline), Url::parse(&failing.to_string()).ok());

        let other_domain = unsafe {
            NSError::errorWithDomain_code_userInfo(
                ns_string!("FixtureDomain"),
                URL_ERROR_OFFLINE,
                None,
            )
        };
        assert_eq!(failure_kind(&other_domain), Failure::Navigation);
        assert_eq!(failing_url(&other_domain), None);

        let blocked = unsafe {
            NSError::errorWithDomain_code_userInfo(ns_string!("WebKitErrorDomain"), 102, None)
        };
        assert_eq!(failure_kind(&blocked), Failure::Cancelled);
    }
}
