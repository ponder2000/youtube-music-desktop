extern crate gpui_kit as gpui;

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, KeyBinding, Menu, MenuItem,
    MouseButton, OsAction, ParentElement, Render, Role, StatefulInteractiveElement, Styled, Task,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions,
    actions, div, px, rgb, size,
};
use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow, NSWindowButton, NSWindowStyleMask, NSWorkspace};
use objc2_foundation::{NSString, NSURL};
use url::Url;
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{
    connectivity, lyrics,
    model::{BrowserEvent, Event, Failure, Model, Phase, Policy, SIGN_IN},
    webview::lyrics as webview_lyrics,
    webview::{AccountTrace, Browser},
};

const APP_NAME: &str = "Youtube Music";
mod fullscreen;
mod glass;
mod settings;
const PRODUCTION_PROFILE: [u8; 16] =
    *uuid::uuid!("4e8f2a75-be97-4818-a03d-720577a70ca6").as_bytes();

actions!(
    music_window,
    [
        Back,
        Forward,
        Reload,
        OpenInBrowser,
        SignInHere,
        Lyrics,
        SignInInBrowser,
        FocusPage,
        OpenSettings,
        ShowWindow,
        CloseWindow,
        Minimize,
        ToggleFullscreen,
        HideApp,
        Quit,
        Cut,
        CopyText,
        Paste,
        SelectAll,
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Smoke,
    SignInTrace,
    AccountRedirectTrace,
    #[cfg(feature = "fixture")]
    Fixture,
}

struct Launch {
    mode: Mode,
    profile: Option<[u8; 16]>,
    policy: Policy,
}

impl Launch {
    fn parse() -> Result<Self, &'static str> {
        let args = std::env::args_os().skip(1).collect::<Vec<_>>();
        match args.as_slice() {
            [] => Ok(Self {
                mode: Mode::Normal,
                profile: Some(PRODUCTION_PROFILE),
                policy: Policy::production(),
            }),
            [flag] if flag == "--smoke" => Ok(Self {
                mode: Mode::Smoke,
                profile: None,
                policy: Policy::production(),
            }),
            [flag] if flag == "--trace-account-redirects" => Ok(Self {
                mode: Mode::AccountRedirectTrace,
                profile: Some(PRODUCTION_PROFILE),
                policy: Policy::production(),
            }),
            #[cfg(feature = "fixture")]
            [flag] if flag == "--trace-sign-in" => Ok(Self {
                mode: Mode::SignInTrace,
                profile: None,
                policy: Policy::production(),
            }),
            #[cfg(feature = "fixture")]
            [flag, url, uuid] if flag == "--fixture" => {
                let url = url.to_str().ok_or("invalid fixture URL")?;
                let policy = fixture_policy(url)?;
                let profile = uuid::Uuid::parse_str(uuid.to_str().ok_or("invalid fixture UUID")?)
                    .map_err(|_| "invalid fixture UUID")?
                    .into_bytes();
                if profile == PRODUCTION_PROFILE {
                    return Err("fixture UUID must differ from the production UUID");
                }
                Ok(Self {
                    mode: Mode::Fixture,
                    profile: Some(profile),
                    policy,
                })
            }
            _ => {
                #[cfg(feature = "fixture")]
                return Err(
                    "usage: music-window [--smoke | --trace-account-redirects | --trace-sign-in | --fixture URL UUID]",
                );
                #[cfg(not(feature = "fixture"))]
                return Err("usage: music-window [--smoke | --trace-account-redirects]");
            }
        }
    }
    fn account_trace(&self) -> AccountTrace {
        match self.mode {
            Mode::SignInTrace => AccountTrace::Isolated,
            Mode::AccountRedirectTrace => AccountTrace::Observe,
            _ => AccountTrace::Off,
        }
    }
}

#[cfg(feature = "fixture")]
fn fixture_policy(url: &str) -> Result<Policy, &'static str> {
    // URL parsing canonicalizes alternate IPv4 forms, so check the literal authority first.
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split(['/', '?', '#']).next());
    if !port
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|digit| digit.is_ascii_digit()))
        || url.chars().any(char::is_control)
        || url.contains('\\')
        || url.trim() != url
    {
        return Err("fixture URL must use http://127.0.0.1 with an explicit port");
    }
    let home = Url::parse(url).map_err(|_| "invalid fixture URL")?;
    Policy::fixture(home)
}

struct Shell {
    launch: Launch,
    model: Model,
    browser: Option<Browser>,
    events: Option<Task<()>>,
    status: Option<&'static str>,
    external: Option<Url>,
    attached: bool,
    committed: bool,
    fallback_reported: bool,
    removing_data: bool,
    data_status: Option<&'static str>,
    loader: Option<glass::GlassLoader>,
    lyrics: Option<Task<()>>,
    lyrics_for: Option<String>,
    lyrics_cache: std::collections::HashMap<String, Result<Vec<lyrics::Line>, String>>,
    offline_backoff: u64,
    offline_epoch: u64,
    offline_recovery: bool,
    offline_probe_failures: u8,
    page_offline: bool,
    page_healthy: bool,
    exit_fullscreen: Option<fullscreen::ExitFullScreen>,
    trace_host: Option<String>,
}

impl Shell {
    fn new(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            launch,
            model: Model::new(),
            browser: None,
            events: None,
            status: None,
            external: None,
            attached: false,
            committed: false,
            fallback_reported: false,
            removing_data: false,
            data_status: None,
            loader: None,
            lyrics: None,
            lyrics_for: None,
            lyrics_cache: std::collections::HashMap::new(),
            offline_backoff: 2,
            offline_epoch: 0,
            offline_recovery: false,
            offline_probe_failures: 0,
            page_offline: false,
            page_healthy: false,
            exit_fullscreen: None,
            trace_host: None,
        };
        shell.exit_fullscreen = fullscreen::ExitFullScreen::install(window);
        shell.build(window, cx);
        shell
    }

    fn report(&self, line: &'static str) {
        if self.launch.mode != Mode::Normal {
            println!("{line}");
        }
    }

    #[cfg_attr(not(feature = "fixture"), allow(dead_code))]
    fn report_dynamic(&self, line: String) {
        if self.launch.mode != Mode::Normal {
            println!("{line}");
        }
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        self.external = None;
        self.attached = false;
        self.committed = false;
        let (sender, receiver) = async_channel::unbounded();
        let (lyrics_sender, lyrics_receiver) = async_channel::unbounded();
        let Ok(browser) = Browser::build(
            window,
            cx,
            self.launch.profile,
            self.launch.policy.clone(),
            self.launch.account_trace(),
            lyrics_sender,
            sender,
        ) else {
            self.fail("Web view couldn’t start.");
            cx.notify();
            return;
        };
        self.browser = Some(browser);
        self.lyrics_for = None;
        self.lyrics = Some(cx.spawn_in(window, async move |shell, cx| {
            while let Ok(message) = lyrics_receiver.recv().await {
                let result = cx.update(|window, cx| {
                    shell.update(cx, |shell, cx| shell.handle_lyrics(message, window, cx))
                });
                if !matches!(result, Ok(Ok(()))) {
                    break;
                }
            }
        }));
        self.events = Some(cx.spawn_in(window, async move |shell, cx| {
            while let Ok(event) = receiver.recv().await {
                let result =
                    cx.update(|_, cx| shell.update(cx, |shell, cx| shell.handle_event(event, cx)));
                if !matches!(result, Ok(Ok(()))) {
                    break;
                }
            }
        }));

        // GPUI delivers frame callbacks before drawing; give the Kit child a frame to lay out.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, Self::attach);
        });
        cx.notify();
    }

    fn attach(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self
            .browser
            .as_ref()
            .filter(|browser| self.launch.mode == Mode::Normal || browser.attached())
        else {
            self.events = None;
            self.browser = None;
            self.fail("Web view couldn’t attach.");
            cx.notify();
            return;
        };
        browser.focus();
        if browser
            .native_window()
            .as_deref()
            .is_some_and(has_custom_frame)
        {
            self.report("native custom frame attached");
        }
        self.report("webview attached");
        self.attached = true;
        let start = if self.launch.mode == Mode::SignInTrace {
            self.report(
                "sign-in trace: temporary profile; relaxed Google and YouTube HTTPS navigation",
            );
            Url::parse(SIGN_IN).expect("valid Music sign-in URL")
        } else {
            self.launch.policy.home().clone()
        };
        self.probe_online(Some(start), cx);
    }

    fn handle_lyrics(
        &mut self,
        message: webview_lyrics::Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message {
            webview_lyrics::Message::Visibility(false) => self.lyrics_for = None,
            webview_lyrics::Message::Visibility(true) => {}
            webview_lyrics::Message::Rendered(count) => {
                if self.launch.mode != Mode::Normal {
                    println!("webview lyrics rendered {count}");
                }
            }
            webview_lyrics::Message::State(track) => {
                let key = format!("{}\0{}\0{}", track.title, track.artist, track.duration);
                if self.lyrics_for.as_deref() == Some(key.as_str()) {
                    return;
                }
                if let Some(found) = self.lyrics_cache.get(&key) {
                    if let Some(browser) = &self.browser {
                        match found {
                            Ok(lines) => browser.show_lyrics(lines, ""),
                            Err(note) => browser.show_lyrics(&[], note),
                        }
                    }
                    self.lyrics_for = Some(key);
                    cx.notify();
                    return;
                }
                self.lyrics_for = Some(key.clone());
                let base = lyrics::base_url(&self.launch.policy);
                cx.spawn_in(window, async move |shell, cx| {
                    let found = cx
                        .background_spawn(async move {
                            // A third-party HTTP stack must never take the player down.
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                lyrics::find(&base, &track)
                            }))
                            .unwrap_or_else(|_| Err("Lyrics lookup failed.".into()))
                        })
                        .await;
                    let _ = shell.update(cx, |shell, cx| {
                        if let Some(browser) = &shell.browser {
                            match found {
                                Ok(lines) => browser.show_lyrics(&lines, ""),
                                Err(note) => {
                                    if shell.launch.mode != Mode::Normal {
                                        println!("webview lyrics error: {note}");
                                    }
                                    browser.show_lyrics(&[], &note)
                                }
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn fail(&mut self, message: &'static str) {
        self.status = Some(message);
        self.report("webview fail");
    }

    fn handle_event(&mut self, event: BrowserEvent, cx: &mut Context<Self>) {
        if let Event::Finished(id) = event.event {
            // WebKit can deliver the finish callback before it publishes the final document title.
            let timer = cx.background_executor().timer(Duration::from_millis(200));
            cx.spawn(async move |shell, cx| {
                timer.await;
                let _ = shell.update(cx, |shell, cx| {
                    let Some(browser) = shell.browser.as_ref() else {
                        return;
                    };
                    let event_kind = match browser.unsupported_page(&shell.launch.policy) {
                        Some(url) => Event::Failed(id, Failure::UnsupportedBrowser, Some(url)),
                        None => Event::Finished(id),
                    };
                    shell.apply_event(
                        BrowserEvent {
                            event: event_kind,
                            ..event
                        },
                        cx,
                    );
                });
            })
            .detach();
            return;
        }
        self.apply_event(event, cx);
    }

    fn apply_event(&mut self, event: BrowserEvent, cx: &mut Context<Self>) {
        let Some(event) = self
            .browser
            .as_ref()
            .and_then(|browser| event.for_generation(browser.generation()))
        else {
            return;
        };
        let changed = self.model.apply(&event, &self.launch.policy);
        if changed
            && matches!(
                event,
                Event::Committed(..) | Event::Finished(_) | Event::Terminated
            )
            && let Some(browser) = &self.browser
        {
            browser.set_document_visible(self.model.has_document());
        }
        match event {
            Event::ResponseStatus(status) => {
                if self.launch.mode != Mode::Normal {
                    println!("webview response HTTP {status}");
                }
                return;
            }
            Event::External(url) => {
                self.external = Some(url);
                self.status = Some("External link.");
                self.report("webview blocked");
            }
            Event::Blocked => {
                self.external = None;
                self.status = Some("Navigation blocked.");
                self.report("webview blocked");
            }
            Event::PopupBlocked { user_link } => {
                if user_link {
                    self.external = None;
                    self.status = Some("Popup blocked. Use Open in Browser if needed.");
                }
                self.report("webview popup blocked");
            }
            Event::OfflinePage(offline) => {
                if offline {
                    if !self.page_offline {
                        self.enter_offline(true, cx);
                    }
                } else {
                    self.page_healthy = true;
                    if self.page_offline {
                        self.page_offline = false;
                        if self.model.phase() != Phase::Failed(Failure::Offline)
                            && self.offline_recovery
                        {
                            self.finish_offline_recovery(cx);
                        }
                    }
                }
                cx.notify();
                return;
            }
            _ if !changed => return,
            Event::Started(_) => {
                self.status = None;
                self.external = None;
                self.committed = false;
                self.page_offline = false;
                self.page_healthy = false;
            }
            Event::Committed(_, url) => {
                if !self.offline_recovery
                    && let Some(browser) = &self.browser
                {
                    browser.set_hidden(false);
                }
                if self.launch.account_trace() != AccountTrace::Off {
                    self.trace_host = url.as_ref().and_then(Url::host_str).map(str::to_owned);
                }
                if url
                    .as_ref()
                    .is_some_and(|url| url.host_str() == Some("accounts.google.com"))
                {
                    self.status = Some("Passkey not working? Choose Try another way.");
                }
                self.committed = url
                    .as_ref()
                    .is_some_and(|url| self.launch.policy.is_site(url));
                if self.launch.mode != Mode::Smoke || self.committed {
                    self.report("webview commit");
                }
            }
            Event::Finished(_) => {
                if self.launch.mode != Mode::Smoke {
                    self.report("webview finish");
                } else if self.committed
                    && self
                        .browser
                        .as_ref()
                        .is_some_and(|browser| browser.attached() && browser.has_music_home_title())
                {
                    self.report("webview finish: YouTube Music");
                    self.report("webview smoke passed");
                    cx.quit();
                }
                if self.offline_recovery {
                    if self.model.phase() == Phase::Failed(Failure::Offline)
                        && self.page_healthy
                        && !self.page_offline
                    {
                        self.model
                            .apply(&Event::OfflinePage(false), &self.launch.policy);
                    }
                    if self.model.phase() == Phase::Ready {
                        self.schedule_recovery_confirmation(cx);
                    }
                }
            }
            Event::Failed(..) if self.model.phase() == Phase::Ready => {}
            Event::Failed(_, Failure::Offline, _) => {
                self.enter_offline(false, cx);
            }
            Event::Failed(_, Failure::UnsupportedBrowser, _) => {
                self.status = None;
                if let Some(browser) = &self.browser {
                    browser.set_hidden(true);
                }
                self.report("webview unsupported browser");
                if self.launch.mode == Mode::Smoke {
                    eprintln!("YouTube Music rejected the system WebView.");
                }
            }
            Event::Failed(..) | Event::Terminated => {
                self.status = None;
                self.report("webview fail");
            }
        }
        cx.notify();
    }

    fn navigate(&mut self, destination: Option<Url>, cx: &mut Context<Self>) {
        let Some(browser) = &self.browser else { return };
        let current = browser.current_url();
        let can_reload = destination.is_none()
            && current.is_some()
            && self.status.is_none()
            && !matches!(self.model.phase(), Phase::Failed(_) | Phase::Terminated);
        self.status = None;
        self.external = None;
        self.committed = false;
        self.fallback_reported = false;
        self.page_offline = false;
        self.page_healthy = false;
        self.offline_recovery = false;
        self.offline_epoch += 1;
        self.model.retire();
        browser.set_hidden(false);
        let id = if let Some(url) = destination {
            browser.load(&url)
        } else if can_reload {
            browser.reload()
        } else {
            let url = self
                .model
                .recovery_url(current.as_ref(), &self.launch.policy);
            browser.load(&url)
        };
        if let Some(id) = id {
            self.model.expect(id);
        } else {
            self.fail("Page couldn’t load.");
        }
        cx.notify();
    }

    fn enter_offline(&mut self, from_page: bool, cx: &mut Context<Self>) {
        self.page_offline = from_page;
        self.page_healthy = false;
        if self.model.phase() != Phase::Failed(Failure::Offline) {
            self.model
                .apply(&Event::OfflinePage(true), &self.launch.policy);
        }
        self.status = None;
        self.offline_recovery = true;
        if let Some(browser) = &self.browser {
            // Hide WebKit's error page or YouTube Music's cached offline promo;
            // the shell shows its own offline screen.
            browser.set_hidden(true);
        }
        self.report(if from_page {
            "webview offline page"
        } else {
            "webview offline"
        });
        self.schedule_offline_retry(cx);
        cx.notify();
    }

    fn probe_online(&mut self, destination: Option<Url>, cx: &mut Context<Self>) {
        self.offline_epoch += 1;
        let epoch = self.offline_epoch;
        let view = self
            .browser
            .as_ref()
            .map(|browser| browser.entity().entity_id());
        let home = self.launch.policy.home().clone();
        cx.spawn(async move |shell, cx| {
            let online = cx
                .background_spawn(async move {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        connectivity::online(&home)
                    }))
                    .unwrap_or(false)
                })
                .await;
            let _ = shell.update(cx, |shell, cx| {
                let same = shell
                    .browser
                    .as_ref()
                    .map(|browser| browser.entity().entity_id())
                    == view;
                if !same || shell.offline_epoch != epoch {
                    return;
                }
                if online {
                    shell.offline_probe_failures = 0;
                    if let Some(destination) = destination {
                        shell.navigate(Some(destination), cx);
                    } else {
                        shell.load_recovery(cx);
                    }
                } else {
                    shell.offline_probe_failures = shell.offline_probe_failures.saturating_add(1);
                    if shell.offline_recovery && shell.offline_probe_failures >= 3 {
                        // Never let an environment specific to the probe (for
                        // example a system proxy) block the site forever.
                        shell.offline_probe_failures = 0;
                        shell.load_recovery(cx);
                    } else {
                        shell.enter_offline(false, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn schedule_offline_retry(&mut self, cx: &mut Context<Self>) {
        let delay = self.offline_backoff.clamp(2, 10);
        self.offline_backoff = (delay * 2).min(10);
        self.offline_epoch += 1;
        let epoch = self.offline_epoch;
        let view = self
            .browser
            .as_ref()
            .map(|browser| browser.entity().entity_id());
        cx.spawn(async move |shell, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(delay))
                .await;
            let _ = shell.update(cx, |shell, cx| {
                let same = shell
                    .browser
                    .as_ref()
                    .map(|browser| browser.entity().entity_id())
                    == view;
                if same
                    && shell.offline_epoch == epoch
                    && shell.model.phase() == Phase::Failed(Failure::Offline)
                {
                    shell.probe_online(None, cx);
                }
            });
        })
        .detach();
    }

    fn schedule_recovery_confirmation(&mut self, cx: &mut Context<Self>) {
        self.offline_epoch += 1;
        let epoch = self.offline_epoch;
        let view = self
            .browser
            .as_ref()
            .map(|browser| browser.entity().entity_id());
        let timer = cx.background_executor().timer(Duration::from_millis(600));
        cx.spawn(async move |shell, cx| {
            timer.await;
            let _ = shell.update(cx, |shell, cx| {
                let same = shell
                    .browser
                    .as_ref()
                    .map(|browser| browser.entity().entity_id())
                    == view;
                if same
                    && shell.offline_epoch == epoch
                    && shell.offline_recovery
                    && shell.model.phase() == Phase::Ready
                    && !shell.page_offline
                {
                    shell.finish_offline_recovery(cx);
                }
            });
        })
        .detach();
    }

    fn finish_offline_recovery(&mut self, cx: &mut Context<Self>) {
        self.offline_epoch += 1;
        self.offline_recovery = false;
        self.page_offline = false;
        self.page_healthy = true;
        self.offline_backoff = 2;
        self.offline_probe_failures = 0;
        if let Some(browser) = &self.browser {
            browser.set_hidden(false);
        }
        self.report("webview online");
        cx.notify();
    }

    fn load_recovery(&mut self, cx: &mut Context<Self>) {
        self.offline_epoch += 1;
        self.offline_recovery = true;
        self.page_offline = false;
        self.page_healthy = false;
        if let Some(browser) = &self.browser {
            browser.set_hidden(true);
        }
        let Some(browser) = &self.browser else { return };
        let current = browser.current_url();
        let url = if self.model.has_document() {
            self.model
                .recovery_url(current.as_ref(), &self.launch.policy)
        } else {
            self.launch.policy.home().clone()
        };
        self.model.retire();
        if let Some(id) = browser.load(&url) {
            self.model.expect(id);
        }
        cx.notify();
    }

    fn retry_offline(&mut self, cx: &mut Context<Self>) {
        self.offline_backoff = 2;
        self.offline_probe_failures = 0;
        self.probe_online(None, cx);
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.removing_data {
            return;
        }
        if self.model.phase() == Phase::Failed(Failure::Offline) || self.offline_recovery {
            self.retry_offline(cx);
            return;
        }
        if self.attached {
            self.navigate(None, cx);
        } else if self.browser.is_none() {
            self.build(window, cx);
        }
    }

    fn clear_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser.as_ref().filter(|_| !self.removing_data) else {
            return;
        };
        let complete = browser.clear_cache();
        self.removing_data = true;
        self.data_status = Some("Clearing cache…");
        cx.notify();
        cx.spawn_in(window, async move |shell, cx| {
            let cleared = complete.recv().await.is_ok();
            let _ = shell.update(cx, |shell, cx| {
                shell.removing_data = false;
                shell.data_status = Some(if cleared {
                    "Cache cleared."
                } else {
                    "Couldn’t clear the cache."
                });
                if cleared {
                    shell.report("webview cache cleared");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_all_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.launch.profile.filter(|_| !self.removing_data) else {
            return;
        };
        self.removing_data = true;
        self.data_status = Some("Deleting website data…");
        self.status = Some("Deleting website data…");
        self.events = None;
        self.lyrics = None;
        self.lyrics_for = None;
        self.lyrics_cache.clear();
        self.browser = None;
        self.attached = false;
        self.model = Model::new();
        self.external = None;
        self.offline_epoch += 1;
        self.offline_recovery = false;
        self.offline_probe_failures = 0;
        self.offline_backoff = 2;
        self.page_offline = false;
        self.page_healthy = false;
        if native_window(window)
            .is_some_and(|native| !native.isVisible() || native.isMiniaturized())
        {
            show_window(window, cx);
        }
        cx.notify();
        // Render without the old WebView before asking WebKit to release its persistent store.
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |_, window, cx| {
                cx.spawn_in(window, async move |shell, cx| {
                    let deleted = crate::webview::delete_profile(profile).await;
                    let _ = cx.update(|window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.removing_data = false;
                            if deleted {
                                shell.data_status = Some("All website data deleted.");
                                shell.report("webview website data deleted");
                                shell.build(window, cx);
                            } else {
                                shell.data_status =
                                    Some("Couldn’t delete website data. Try again.");
                                shell.status = Some(
                                    "Couldn’t delete website data. Use Website Data to retry.",
                                );
                                cx.notify();
                            }
                        })
                    });
                })
                .detach();
            });
        });
    }

    fn history(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(browser) = self.browser.as_ref() else {
            return;
        };
        let id = if forward {
            browser.forward()
        } else {
            browser.back()
        };
        if let Some(id) = id {
            self.model.expect_history(id);
            self.external = None;
            self.status = None;
            cx.notify();
            browser.focus();
        }
    }

    fn open_in_browser(&mut self, cx: &mut Context<Self>) {
        let current = self.browser.as_ref().and_then(Browser::current_url);
        self.open_url(self.launch.policy.browser_url(current.as_ref()), cx);
    }

    fn open_pending_link(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.external.clone() {
            self.open_url(url, cx);
        }
    }

    fn open_url(&mut self, url: Url, cx: &mut Context<Self>) {
        const BROWSER_ERROR: &str = "Couldn’t open the default browser.";
        let opened = NSURL::URLWithString(&NSString::from_str(url.as_str()))
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
        if !opened {
            self.status = Some(BROWSER_ERROR);
        } else if self.status == Some(BROWSER_ERROR) {
            self.status = None;
        }
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.model.phase();
        let status = self.status.unwrap_or(match phase {
            Phase::Loading | Phase::Ready => "",
            Phase::Failed(Failure::Offline) => "You’re offline.",
            Phase::Failed(Failure::UnsupportedBrowser) => {
                "YouTube Music blocks this WebView. Use Open in Browser."
            }
            Phase::Failed(_) => "Page couldn’t load.",
            Phase::Terminated => "The web process stopped.",
        });
        let resetting = self.removing_data && self.browser.is_none();
        let progress = if resetting {
            self.data_status
        } else if phase == Phase::Loading && status.is_empty() {
            Some("Loading YouTube Music…")
        } else {
            None
        };
        glass::GlassLoader::sync(&mut self.loader, progress, window, true);
        let centered = resetting || !self.model.has_document();
        let accent = rgb(0xa4aaff);
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(20.))
            .border_1()
            .border_color(rgb(0x454651))
            .bg(rgb(0x171820))
            .text_color(rgb(0xf0f0f4))
            .p(px(5.))
            .children((self.launch.account_trace() != AccountTrace::Off).then(|| {
                let host = self.trace_host.as_deref().unwrap_or("not yet loaded");
                let label = if self.launch.mode == Mode::SignInTrace {
                    "Temporary sign-in trace"
                } else {
                    "Account redirect trace · normal profile"
                };
                div()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .child(format!("{label} · Current host: {host}"))
            }))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                let rim = px(6.);
                let size = window.viewport_size();
                let point = event.position;
                if point.x < rim
                    || point.x >= size.width - rim
                    || point.y < rim
                    || point.y >= size.height - rim
                {
                    window.start_window_move();
                }
            });
        if phase == Phase::Failed(Failure::Offline) {
            return root.child(div().flex_1().flex().items_center().justify_center().p_8().child(
                glass::panel(true)
                    .max_w(px(380.))
                    .p_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .text_center()
                    .child(div().text_xl().font_weight(gpui::FontWeight::SEMIBOLD).child("No internet connection"))
                    .child(div().text_sm().child("Check your Wi-Fi or network. This window reconnects on its own as soon as the connection is back."))
                    .child(
                        div()
                            .id("retry-offline")
                            .role(Role::Button)
                            .aria_label("Retry now")
                            .focusable()
                            .tab_index(0)
                            .rounded_full()
                            .bg(gpui::rgba(0xffffff12))
                            .px_3()
                            .py_2()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .child("Retry now")
                            .on_key_down(cx.listener(|shell, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    shell.retry_offline(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .on_click(cx.listener(|shell, _, _, cx| shell.retry_offline(cx))),
                    ),
            ));
        }
        if phase == Phase::Failed(Failure::UnsupportedBrowser) {
            if self.launch.mode != Mode::Normal {
                println!(
                    "fallback debug reported={} hidden={:?}",
                    self.fallback_reported,
                    self.browser.as_ref().map(Browser::is_hidden)
                );
            }
            if self.launch.mode != Mode::Normal && !self.fallback_reported {
                self.fallback_reported = true;
                if self.browser.as_ref().is_some_and(Browser::is_hidden) {
                    self.report("native fallback visible");
                    if self.launch.mode == Mode::Smoke {
                        std::process::exit(1);
                    }
                }
            }
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_8()
                    .child(
                        glass::panel(true)
                            .max_w(px(390.0))
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .text_center()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Listen in your browser"),
                            )
                            .child(
                                div().text_sm().child(
                                    self.status
                                        .unwrap_or("YouTube Music doesn’t support this window."),
                                ),
                            )
                            .child(
                                div()
                                    .id("browser-fallback")
                                    .role(Role::Button)
                                    .aria_label("Open YouTube Music in Browser")
                                    .focusable()
                                    .tab_index(0)
                                    .rounded_full()
                                    .bg(gpui::rgba(0xffffff12))
                                    .px_3()
                                    .py_2()
                                    .text_color(accent)
                                    .cursor_pointer()
                                    .hover(|style| style.underline())
                                    .child("Open in Browser ↗")
                                    .on_key_down(cx.listener(
                                        |shell, event: &gpui::KeyDownEvent, _, cx| {
                                            if matches!(
                                                event.keystroke.key.as_str(),
                                                "enter" | "space"
                                            ) {
                                                shell.open_in_browser(cx);
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .on_click(
                                        cx.listener(|shell, _, _, cx| shell.open_in_browser(cx)),
                                    ),
                            ),
                    ),
            );
        }
        root.children((!status.is_empty() && !resetting).then(|| {
            glass::panel(true)
                .my_1()
                .px_3()
                .py_1()
                .text_sm()
                .child(status)
                .children(self.external.as_ref().map(|_| {
                    div()
                        .id("open-external")
                        .role(Role::Button)
                        .focusable()
                        .tab_index(0)
                        .text_color(accent)
                        .cursor_pointer()
                        .child("Open Link ↗")
                        .on_key_down(cx.listener(|shell, event: &gpui::KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                shell.open_pending_link(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .on_click(cx.listener(|shell, _, _, cx| shell.open_pending_link(cx)))
                }))
        }))
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .children(self.browser.as_ref().map(Browser::entity))
                .children(self.loader.as_ref().map(|loader| {
                    let overlay = div().absolute().flex().items_center().justify_center();
                    let overlay = if centered {
                        overlay.inset_0()
                    } else {
                        overlay.top_4().right_4()
                    };
                    overlay.child(loader.element())
                })),
        )
    }
}

fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
    native_view(window)?.window()
}

fn native_view(window: &Window) -> Option<&NSView> {
    let handle = <Window as HasWindowHandle>::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // The live GPUI Window borrows its AppKit content view through this handle.
    Some(unsafe { handle.ns_view.cast::<NSView>().as_ref() })
}

fn has_custom_frame(window: &NSWindow) -> bool {
    !window.isOpaque()
        && window.hasShadow()
        && window
            .styleMask()
            .contains(NSWindowStyleMask::FullSizeContentView)
        && window.toolbar().is_none()
        && window
            .standardWindowButton(NSWindowButton::CloseButton)
            .is_some_and(|button| button.isHiddenOrHasHiddenAncestor())
}

fn restore(native: &NSWindow) {
    if native.isMiniaturized() {
        native.deminiaturize(None);
    }
    native.makeKeyAndOrderFront(None);
}

fn show_window(window: &mut Window, cx: &mut Context<Shell>) {
    if let Some(native) = native_window(window) {
        // AppKit may request a frame synchronously while making this window key.
        window.spawn(cx, async move |_| restore(&native)).detach();
    }
}

fn on_window_action<A: gpui::Action>(
    cx: &mut App,
    window: WindowHandle<Shell>,
    action: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + Copy + 'static,
) {
    cx.on_action(move |_: &A, cx| {
        // GPUI removes the active window from its registry during action dispatch.
        cx.defer(move |cx| {
            let _ = window.update(cx, action);
        });
    });
}

fn install_menus(
    window: WindowHandle<Shell>,
    cx: &mut App,
) -> Rc<Cell<Option<WindowHandle<settings::Settings>>>> {
    let settings_window = Rc::new(Cell::<Option<WindowHandle<settings::Settings>>>::new(None));
    let open_settings = settings_window.clone();
    cx.on_action(move |_: &OpenSettings, cx| {
        let open_settings = open_settings.clone();
        cx.defer(move |cx| {
            if let Some(settings) = open_settings.get()
                && settings
                    .update(cx, |_, window, cx| {
                        if let Some(native) = native_window(window) {
                            window.spawn(cx, async move |_| restore(&native)).detach();
                        }
                    })
                    .is_ok()
            {
                return;
            }
            let report = window
                .read(cx)
                .is_ok_and(|shell| shell.launch.mode != Mode::Normal);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(370.)), cx)),
                    window_background: WindowBackgroundAppearance::Blurred,
                    is_resizable: false,
                    is_minimizable: false,
                    ..WindowOptions::default()
                },
                |settings, cx| {
                    settings.set_window_title("Youtube Music Settings");
                    cx.new(|cx| settings::Settings::new(window, settings, cx))
                },
            );
            if report && opened.is_ok() {
                println!("native settings opened");
            }
            open_settings.set(opened.ok());
        });
    });
    on_window_action::<Back>(cx, window, |shell, _, cx| shell.history(false, cx));
    on_window_action::<Forward>(cx, window, |shell, _, cx| shell.history(true, cx));
    on_window_action::<Reload>(cx, window, Shell::retry);
    on_window_action::<OpenInBrowser>(cx, window, |shell, _, cx| shell.open_in_browser(cx));
    on_window_action::<SignInHere>(cx, window, |shell, _, cx| {
        let url = Url::parse(SIGN_IN).expect("valid Music sign-in URL");
        shell.navigate(Some(url), cx);
    });
    on_window_action::<Lyrics>(cx, window, |shell, _, _| {
        if let Some(browser) = &shell.browser {
            browser.toggle_lyrics();
        }
    });
    on_window_action::<SignInInBrowser>(cx, window, |shell, _, cx| {
        shell.open_url(Url::parse(SIGN_IN).expect("valid Music sign-in URL"), cx);
    });
    on_window_action::<FocusPage>(cx, window, |shell, _, _| {
        if let Some(browser) = &shell.browser {
            browser.focus();
        }
    });
    on_window_action::<ShowWindow>(cx, window, |_, window, cx| show_window(window, cx));
    let close_settings = settings_window.clone();
    cx.on_action(move |_: &CloseWindow, cx| {
        let settings = close_settings.get();
        let active = cx.active_window();
        cx.defer(move |cx| {
            if let Some(settings) = settings
                && Some(settings.into()) == active
            {
                let _ = settings.update(cx, |_, window, _| window.remove_window());
            } else {
                let _ = window.update(cx, |_, window, cx| {
                    if let Some(native) = native_window(window) {
                        window
                            .spawn(cx, async move |_| native.performClose(None))
                            .detach();
                    }
                });
            }
        });
    });
    on_window_action::<Minimize>(cx, window, |_, window, cx| {
        if let Some(native) = native_window(window) {
            window
                .spawn(cx, async move |_| native.miniaturize(None))
                .detach();
        }
    });
    on_window_action::<ToggleFullscreen>(cx, window, |_, window, _| window.toggle_fullscreen());
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([
        KeyBinding::new("cmd-[", Back, None),
        KeyBinding::new("cmd-]", Forward, None),
        KeyBinding::new("cmd-r", Reload, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-shift-o", OpenInBrowser, None),
        KeyBinding::new("cmd-l", Lyrics, None),
        KeyBinding::new("cmd-shift-l", FocusPage, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-x", Cut, None),
        KeyBinding::new("cmd-c", CopyText, None),
        KeyBinding::new("cmd-v", Paste, None),
        KeyBinding::new("cmd-a", SelectAll, None),
    ]);
    cx.set_menus([
        Menu::new(APP_NAME).items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::action("Hide Youtube Music", HideApp),
            MenuItem::action("Quit Youtube Music", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", CopyText, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Back", Back),
            MenuItem::action("Forward", Forward),
            MenuItem::action("Reload or Retry", Reload),
            MenuItem::action("Open in Browser", OpenInBrowser),
            MenuItem::action("Show Lyrics", Lyrics),
            MenuItem::action("Sign In to This App…", SignInHere),
            MenuItem::action("Sign In in Default Browser…", SignInInBrowser),
            MenuItem::action("Focus Page", FocusPage),
            MenuItem::action("Toggle Full Screen", ToggleFullscreen),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Show Youtube Music", ShowWindow),
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Close", CloseWindow),
        ]),
    ]);
    settings_window
}

#[cfg(feature = "fixture")]
fn fixture_commands(
    window: WindowHandle<Shell>,
    settings_window: Rc<Cell<Option<WindowHandle<settings::Settings>>>>,
    cx: &mut App,
) {
    use std::io::BufRead as _;

    // shortcut: one delayed AppKit state check for fixture animations; use native notifications if needed.
    const ANIMATION: Duration = Duration::from_secs(1);
    let (sender, receiver) = async_channel::unbounded();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send_blocking(line).is_err() {
                return;
            }
        }
    });
    cx.spawn(async move |cx| {
        let mut hidden = None;
        let snapshot = |shell: &mut Shell, window: &mut Window, _: &mut Context<Shell>| {
            let browser = shell.browser.as_ref()?;
            Some((native_window(window)?, browser.entity().entity_id()))
        };
        while let Ok(line) = receiver.recv().await {
            match line.trim() {
                "reload" => {
                    cx.update(|cx| cx.dispatch_action(&Reload));
                }
                "back" => {
                    cx.update(|cx| cx.dispatch_action(&Back));
                }
                "loader" => {
                    let _ = window.update(cx, |_, window, cx| {
                        cx.on_next_frame(window, |_, window, cx| {
                            cx.on_next_frame(window, |shell, _, _| {
                                let visible = shell
                                    .loader
                                    .as_ref()
                                    .is_some_and(glass::GlassLoader::is_attached);
                                shell.report(if visible {
                                    "native loader visible"
                                } else {
                                    "native loader hidden"
                                });
                            });
                        });
                    });
                }
                "visible" => {
                    let _ = window.update(cx, |shell, _, _| {
                        let attached = shell.browser.as_ref().is_some_and(Browser::attached);
                        shell.report_dynamic(format!("webview attached={attached}"));
                    });
                }
                "hidden" => {
                    let _ = window.update(cx, |shell, _, _| {
                        let hidden = shell.browser.as_ref().is_some_and(Browser::is_hidden);
                        shell.report_dynamic(format!("webview hidden={hidden}"));
                    });
                }
                "fullscreen" => {
                    cx.update(|cx| cx.dispatch_action(&ToggleFullscreen));
                }
                "exit fullscreen" => {
                    let _ = window.update(cx, |shell, _, _| {
                        if let Some(button) = &shell.exit_fullscreen {
                            button.click();
                        }
                    });
                }
                "fullscreen state" => {
                    let _ = window.update(cx, |shell, window, _| {
                        let fullscreen = native_window(window).is_some_and(|native| {
                            native.styleMask().contains(NSWindowStyleMask::FullScreen)
                        });
                        let exit = shell
                            .exit_fullscreen
                            .as_ref()
                            .is_some_and(|button| button.is_visible());
                        let native = native_window(window).map(|native| native.frame());
                        shell.report_dynamic(format!(
                            "fullscreen={fullscreen} exit_button={exit} frame={native:?}"
                        ));
                    });
                }
                "lyrics" => {
                    cx.update(|cx| cx.dispatch_action(&Lyrics));
                }
                "settings" => {
                    cx.update(|cx| cx.dispatch_action(&OpenSettings));
                }
                "clear cache" | "delete data" => {
                    if let Some(settings) = settings_window.get() {
                        let action = if line.trim() == "clear cache" {
                            settings::Settings::clear_cache
                        } else {
                            settings::Settings::confirm_delete
                        };
                        let _ = settings.update(cx, action);
                    }
                }
                "sheet cancel" | "sheet confirm" => {
                    if let Some(settings) = settings_window.get()
                        && let Ok(Some(native)) =
                            settings.update(cx, |_, window, _| native_window(window))
                        && let Some(sheet) = native.attachedSheet()
                    {
                        let response = if line.trim() == "sheet confirm" {
                            objc2_app_kit::NSAlertSecondButtonReturn
                        } else {
                            objc2_app_kit::NSAlertFirstButtonReturn
                        };
                        native.endSheet_returnCode(&sheet, response);
                    }
                }
                "media click" | "media space" => {
                    if let Ok(Some(native)) = window.update(cx, |shell, _, _| {
                        let browser = shell.browser.as_ref()?;
                        browser.focus();
                        browser.native_window()
                    }) {
                        fixture_media_event(&native, line.trim() == "media space");
                    }
                }
                "media state" => {
                    let _ = window.update(cx, |shell, _, _| {
                        if let Some(browser) = &shell.browser {
                            browser.fixture_media_state();
                        }
                    });
                }
                "close" => {
                    if let Ok(Some((native, view))) = window.update(cx, snapshot) {
                        native.performClose(None);
                        hidden = (!native.isVisible()).then_some((native, view));
                    }
                }
                "minimize" => {
                    if let Ok(Some((native, view))) = window.update(cx, snapshot) {
                        native.miniaturize(None);
                        if !native.isMiniaturized() {
                            cx.background_executor().timer(ANIMATION).await;
                        }
                        hidden = if native.isMiniaturized() {
                            println!("webview minimized");
                            Some((native, view))
                        } else {
                            None
                        };
                    }
                }
                "reopen" => {
                    let Ok(Some(native)) = window.update(cx, |_, window, _| native_window(window))
                    else {
                        continue;
                    };
                    restore(&native);
                    if native.isMiniaturized() || !native.isVisible() {
                        cx.background_executor().timer(ANIMATION).await;
                    }
                    let expected_view = hidden.take().and_then(|(hidden, view)| {
                        (Retained::as_ptr(&hidden) == Retained::as_ptr(&native)).then_some(view)
                    });
                    let _ = window.update(cx, |shell, _, _| {
                        let still_attached = shell.browser.as_ref().is_some_and(|browser| {
                            expected_view == Some(browser.entity().entity_id())
                                && browser.attached()
                                && browser.native_window().is_some_and(|parent| {
                                    Retained::as_ptr(&parent) == Retained::as_ptr(&native)
                                })
                        });
                        if native.isVisible() && still_attached {
                            shell.report("webview reopen");
                        }
                    });
                }
                "quit" => {
                    cx.update(|cx| cx.quit());
                    break;
                }
                _ => {}
            }
        }
    })
    .detach();
}

#[cfg(feature = "fixture")]
fn fixture_media_event(window: &NSWindow, space: bool) {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::{NSPoint, ns_string};

    let bounds = window.contentView().expect("fixture content view").bounds();
    let center = NSPoint::new(bounds.size.width / 2., bounds.size.height / 2.);
    let flags = NSEventModifierFlags::empty();
    let number = window.windowNumber();
    if space {
        let key = ns_string!(" ");
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            if let Some(event) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind, center, flags, 0., number, None, key, key, false, 49,
            ) {
                window.sendEvent(&event);
            }
        }
    } else {
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            if let Some(event) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, center, flags, 0., number, None, 0, 1, 1.,
            ) {
                window.sendEvent(&event);
            }
        }
    }
}

pub fn run() {
    let launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let mode = launch.mode;
    let window = Rc::new(Cell::<Option<WindowHandle<Shell>>>::new(None));
    let reopen = window.clone();
    let app = gpui::application();
    app.on_reopen(move |cx| {
        if let Some(window) = reopen.get() {
            let _ = window.update(cx, |_, window, cx| show_window(window, cx));
        }
    });
    app.run(move |cx| {
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(
                    None,
                    size(px(1000.0), px(700.0)),
                    cx,
                )),
                window_min_size: Some(size(px(700.0), px(480.0))),
                titlebar: Some(TitlebarOptions {
                    appears_transparent: true,
                    ..TitlebarOptions::default()
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                app_owns_titlebar_drag: true,
                ..WindowOptions::default()
            },
            |window, cx| {
                window.set_window_title(APP_NAME);
                window.set_native_titlebar_visibility(false);
                if let Some(native) = native_window(window) {
                    native.setHasShadow(true);
                }
                window.on_window_should_close(cx, |window, _| {
                    if let Some(native) = native_window(window) {
                        native.orderOut(None);
                    }
                    false
                });
                cx.new(|cx| Shell::new(launch, window, cx))
            },
        ) else {
            eprintln!("Couldn’t open {APP_NAME}.");
            if mode == Mode::Smoke {
                std::process::exit(1);
            }
            cx.quit();
            return;
        };
        window.set(Some(handle));
        let _settings_window = install_menus(handle, cx);
        #[cfg(feature = "fixture")]
        if mode == Mode::Fixture {
            fixture_commands(handle, _settings_window, cx);
        }
        if mode == Mode::Smoke {
            let timer = cx.background_executor().timer(Duration::from_secs(45));
            cx.spawn(async move |_| {
                timer.await;
                eprintln!("webview fail (smoke timed out)");
                std::process::exit(1);
            })
            .detach();
        }
        cx.activate(true);
    });
}

#[cfg(all(test, feature = "fixture"))]
mod tests {
    use super::fixture_policy;

    #[test]
    fn fixture_requires_literal_ipv4_loopback() {
        assert!(fixture_policy("http://127.0.0.1:1234/start").is_ok());
        for url in [
            "http://127.1:1234/",
            "http://2130706433:1234/",
            "http://127.0.0.1:1234@localhost/",
            "http://127.0.0.1:1234\\start",
        ] {
            assert!(fixture_policy(url).is_err(), "{url}");
        }
    }
}
