use super::gpui::prelude::FluentBuilder;
use super::gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Subscription, Window, WindowAppearance, WindowHandle, div,
    rgb, rgba,
};
use objc2::{MainThreadOnly, rc::Retained};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSWorkspace};
use objc2_foundation::{NSURL, ns_string};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use super::{Mode, Shell, glass, native_window};

pub(super) struct Settings {
    main: WindowHandle<Shell>,
    login: Option<Retained<SMAppService>>,
    login_error: Option<String>,
    confirming: bool,
    loader: Option<glass::GlassLoader>,
    _profile_updates: Option<Subscription>,
}

impl Settings {
    pub(super) fn new(
        main: WindowHandle<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_normal = main
            .read(cx)
            .is_ok_and(|shell| shell.launch.mode == Mode::Normal);
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();
        Self {
            main,
            login: is_normal.then(|| unsafe { SMAppService::mainAppService() }),
            login_error: None,
            confirming: false,
            loader: None,
            _profile_updates: main
                .entity(cx)
                .ok()
                .map(|shell| cx.observe(&shell, |_, _, cx| cx.notify())),
        }
    }

    fn toggle_login(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = &self.login else { return };
        let result = unsafe {
            match service.status() {
                SMAppServiceStatus::Enabled => service.unregisterAndReturnError(),
                SMAppServiceStatus::RequiresApproval => {
                    SMAppService::openSystemSettingsLoginItems();
                    Ok(())
                }
                _ => service.registerAndReturnError(),
            }
        };
        self.login_error = result
            .err()
            .map(|error| error.localizedDescription().to_string());
        cx.notify();
    }

    pub(super) fn clear_cache(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.confirming {
            let _ = self.main.update(cx, Shell::clear_cache);
        }
    }

    pub(super) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(shell) = self.main.read(cx) else {
            return;
        };
        if self.confirming || shell.removing_data || shell.launch.profile.is_none() {
            return;
        }
        let report = shell.launch.mode != Mode::Normal;
        let Some(native) = native_window(window) else {
            return;
        };
        self.confirming = true;
        cx.notify();
        cx.spawn_in(window, async move |settings, cx| {
            let alert = NSAlert::new(native.mtm());
            alert.setMessageText(ns_string!("Delete all website data?"));
            alert.setInformativeText(ns_string!(
                "This signs you out and clears local website data. Your online library stays."
            ));
            alert.addButtonWithTitle(ns_string!("Cancel"));
            alert
                .addButtonWithTitle(ns_string!("Delete All Data"))
                .setHasDestructiveAction(true);
            let (send, receive) = async_channel::bounded(1);
            let done = block2::RcBlock::new(move |response| {
                let _ = send.try_send(response);
            });
            alert.beginSheetModalForWindow_completionHandler(&native, Some(&done));
            if report {
                println!("native data sheet confirm");
            }
            let confirmed = receive.recv().await == Ok(NSAlertSecondButtonReturn);
            let _ = settings.update(cx, |settings, cx| {
                settings.confirming = false;
                if confirmed {
                    let _ = settings.main.update(cx, Shell::delete_all_data);
                } else if report {
                    println!("native data sheet dismissed");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_credit(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(url) = NSURL::URLWithString(ns_string!("https://x.com/chothathanos")) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (background, foreground, secondary, button, hover, edge, danger) = if dark {
            (
                0x1c1b2bc8, 0xf3f2f6, 0xb6b5c1, 0xffffff14, 0xffffff2b, 0xffffff28, 0xff9099,
            )
        } else {
            (
                0xf0eaf5b8, 0x202027, 0x575562, 0xffffff7a, 0xffffffda, 0xfffffff0, 0xad1930,
            )
        };
        let (clear_enabled, delete_enabled, busy, data_status) = self
            .main
            .read_with(cx, |shell, _| {
                let available =
                    shell.launch.profile.is_some() && !self.confirming && !shell.removing_data;
                (
                    available && shell.browser.is_some(),
                    available,
                    shell.removing_data,
                    shell.data_status,
                )
            })
            .unwrap_or_default();
        glass::GlassLoader::sync(
            &mut self.loader,
            data_status.filter(|_| busy),
            window,
            false,
        );
        let login_label = match self
            .login
            .as_ref()
            .map(|service| unsafe { service.status() })
        {
            Some(SMAppServiceStatus::Enabled) => "Turn Off",
            Some(SMAppServiceStatus::RequiresApproval) => "Review in System Settings",
            Some(_) => "Turn On",
            None => "Unavailable",
        };
        let control =
            |id,
             label,
             text,
             enabled,
             color,
             action: fn(&mut Settings, &mut Window, &mut Context<Settings>)| {
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(edge))
                    .px_3()
                    .py_2()
                    .text_sm()
                    .bg(rgba(button))
                    .text_color(rgb(color))
                    .child(text)
                    .when(enabled, |button| {
                        button
                            .focusable()
                            .tab_index(0)
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(hover)))
                            .focus(|style| style.bg(rgba(hover)).border_color(rgb(foreground)))
                            .on_click(cx.listener(move |settings, _, window, cx| {
                                action(settings, window, cx)
                            }))
                            .on_key_down(cx.listener(
                                move |settings, event: &super::gpui::KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        action(settings, window, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                    })
            };
        div()
            .size_full()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .bg(rgba(background))
            .text_color(rgb(foreground))
            .child(
                glass::panel(dark)
                    .p_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child("Open at Login")
                    .child(control(
                        "login",
                        format!("Open at Login: {login_label}"),
                        login_label,
                        self.login.is_some(),
                        foreground,
                        Self::toggle_login,
                    )),
            )
            .children(
                self.login_error
                    .clone()
                    .map(|error| div().text_sm().text_color(rgb(danger)).child(error)),
            )
            .child(
                glass::panel(dark)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child("Website Data")
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(control(
                                "clear",
                                "Clear Cache".to_string(),
                                "Clear Cache",
                                clear_enabled,
                                if clear_enabled { foreground } else { secondary },
                                Self::clear_cache,
                            ))
                            .child(control(
                                "delete",
                                "Delete All Data".to_string(),
                                "Delete All Data…",
                                delete_enabled,
                                if delete_enabled { danger } else { secondary },
                                Self::confirm_delete,
                            )),
                    )
                    .children(self.loader.as_ref().map(glass::GlassLoader::element))
                    .children(
                        data_status
                            .filter(|_| !busy)
                            .map(|status| div().text_sm().text_color(rgb(secondary)).child(status)),
                    ),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .text_color(rgb(secondary))
                    .child("Developed by")
                    .child(control(
                        "credit",
                        "Open @chothathanos on X".to_string(),
                        "@chothathanos ↗",
                        true,
                        foreground,
                        Self::open_credit,
                    )),
            )
    }
}
