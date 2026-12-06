use super::{
    gpui::{IntoElement, LinearColorStop, Styled, Window, canvas, div, linear_gradient, px, rgba},
    native_view,
};
use objc2::{MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyClass};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSControlSize,
    NSProgressIndicator, NSProgressIndicatorStyle, NSTextField, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

const WIDTH: f64 = 216.;
const HEIGHT: f64 = 40.;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct LoadingOverlay;

    impl LoadingOverlay {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            // The overlay must not take clicks away from the embedded player.
            std::ptr::null_mut()
        }
    }
);

pub(super) struct GlassLoader {
    view: Retained<LoadingOverlay>,
    label: Retained<NSTextField>,
    spinner: Retained<NSProgressIndicator>,
    message: &'static str,
}

impl GlassLoader {
    pub(super) fn sync(
        loader: &mut Option<Self>,
        message: Option<&'static str>,
        window: &Window,
        force_dark: bool,
    ) {
        match (loader.as_mut(), message) {
            (Some(loader), Some(message)) => {
                if loader.message != message {
                    loader.label.setStringValue(&NSString::from_str(message));
                    loader.message = message;
                }
            }
            (None, Some(message)) => *loader = Self::new(window, message, force_dark),
            (_, None) => *loader = None,
        }
    }

    fn new(window: &Window, message: &'static str, force_dark: bool) -> Option<Self> {
        let mtm = native_view(window)?.mtm();
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT));
        let view = mtm.alloc::<LoadingOverlay>().set_ivars(());
        let view: Retained<LoadingOverlay> =
            unsafe { msg_send![super(view), initWithFrame: frame] };
        let content = NSView::initWithFrame(mtm.alloc(), frame);
        let material = material(mtm, frame, &content);
        if force_dark {
            material.setAppearance(
                NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
            );
        }
        view.addSubview(&material);

        let spinner = NSProgressIndicator::initWithFrame(
            mtm.alloc(),
            NSRect::new(NSPoint::new(14., 12.), NSSize::new(16., 16.)),
        );
        spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        spinner.setControlSize(NSControlSize::Small);
        spinner.setIndeterminate(true);
        content.addSubview(&spinner);
        let label = NSTextField::labelWithString(&NSString::from_str(message), mtm);
        label.setFrame(NSRect::new(NSPoint::new(40., 11.), NSSize::new(164., 18.)));
        content.addSubview(&label);
        unsafe { spinner.startAnimation(None) };
        Some(Self {
            view,
            label,
            spinner,
            message,
        })
    }

    pub(super) fn element(&self) -> impl IntoElement + use<> {
        let view = self.view.clone();
        canvas(
            move |bounds, window, _| {
                let Some(host) = native_view(window) else {
                    return;
                };
                let x = f64::from(bounds.origin.x);
                let y = f64::from(bounds.origin.y);
                let y = if host.isFlipped() {
                    y
                } else {
                    host.bounds().size.height - y - HEIGHT
                };
                view.setFrameOrigin(NSPoint::new(x, y));
                if !host
                    .subviews()
                    .lastObject()
                    .as_deref()
                    .is_some_and(|last| std::ptr::eq(last, &**view))
                {
                    host.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Above, None);
                }
            },
            |_, _, _, _| {},
        )
        .w(px(WIDTH as f32))
        .h(px(HEIGHT as f32))
        .flex_none()
    }

    #[cfg(feature = "fixture")]
    pub(super) fn is_attached(&self) -> bool {
        unsafe { self.view.superview() }.is_some() && !self.view.isHiddenOrHasHiddenAncestor()
    }
}

impl Drop for GlassLoader {
    fn drop(&mut self) {
        unsafe { self.spinner.stopAnimation(None) };
        self.view.removeFromSuperview();
    }
}

fn material(mtm: MainThreadMarker, frame: NSRect, content: &NSView) -> Retained<NSView> {
    if let Some(class) = AnyClass::get(c"NSGlassEffectView") {
        // Resolve the public macOS 26 class at runtime to keep macOS 14 compatibility.
        let view: Retained<NSView> = unsafe { msg_send![class, new] };
        view.setFrame(frame);
        unsafe {
            let _: () = msg_send![&view, setCornerRadius: HEIGHT / 2.];
            let _: () = msg_send![&view, setContentView: content];
        }
        return view;
    }

    let blur = NSVisualEffectView::initWithFrame(mtm.alloc(), frame);
    blur.setMaterial(NSVisualEffectMaterial::Popover);
    blur.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
    blur.setState(NSVisualEffectState::Active);
    blur.setWantsLayer(true);
    if let Some(layer) = blur.layer() {
        layer.setCornerRadius(HEIGHT / 2.);
        layer.setMasksToBounds(true);
    }
    blur.addSubview(content);
    blur.into_super()
}

pub(super) fn panel(dark: bool) -> super::gpui::Div {
    let (highlight, fill, edge) = if dark {
        (0xf2e5ff24, 0xffffff0a, 0xffffff28)
    } else {
        (0xffffffcf, 0xffffff50, 0xffffffb0)
    };
    div()
        .rounded(px(18.))
        .border_1()
        .border_color(rgba(edge))
        .bg(linear_gradient(
            155.,
            LinearColorStop {
                color: rgba(highlight).into(),
                percentage: 0.,
            },
            LinearColorStop {
                color: rgba(fill).into(),
                percentage: 1.,
            },
        ))
}
