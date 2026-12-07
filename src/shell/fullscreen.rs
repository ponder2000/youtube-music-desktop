use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::NSObject,
};
use objc2_app_kit::{
    NSButton, NSControlSize, NSWindow, NSWindowDidEnterFullScreenNotification,
    NSWindowDidExitFullScreenNotification, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect,
    NSSize, NSString,
};

use super::native_view;

/// A visible escape hatch while the title bar and menu bar are hidden.
pub(super) struct ExitFullScreen {
    button: Retained<NSButton>,
    // NSButton's target is weak.
    _target: Retained<ExitTarget>,
    observers: Vec<Retained<objc2::runtime::ProtocolObject<dyn NSObjectProtocol>>>,
}

impl ExitFullScreen {
    pub(super) fn install(window: &super::gpui::Window) -> Option<Self> {
        let host = native_view(window)?;
        let native = host.window()?;
        let mtm = MainThreadMarker::new()?;
        let bounds = host.bounds();
        let frame = NSRect::new(
            NSPoint::new(bounds.size.width - 166., bounds.size.height - 48.),
            NSSize::new(150., 32.),
        );
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Exit Full Screen"),
                None,
                None,
                mtm,
            )
        };
        button.setFrame(frame);
        button.setBezelStyle(objc2_app_kit::NSBezelStyle::AccessoryBarAction);
        button.setControlSize(NSControlSize::Small);
        button.setWantsLayer(true);
        button.setHidden(true);
        button.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin,
        );
        let target = ExitTarget::new(mtm, native.clone());
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(objc2::sel!(leaveFullScreen:)));
        }
        host.addSubview(&button);

        let update = {
            let button = button.clone();
            let native = native.clone();
            block2::RcBlock::new(move |_: core::ptr::NonNull<NSNotification>| {
                let fullscreen = native.styleMask().contains(NSWindowStyleMask::FullScreen);
                button.setHidden(!fullscreen);
            })
        };
        let center = NSNotificationCenter::defaultCenter();
        let mut observers = Vec::new();
        for name in unsafe {
            [
                NSWindowDidEnterFullScreenNotification,
                NSWindowDidExitFullScreenNotification,
            ]
        } {
            let observer = unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    Some(&native),
                    None,
                    &update,
                )
            };
            observers.push(observer);
        }
        Some(Self {
            button,
            _target: target,
            observers,
        })
    }

    #[cfg(feature = "fixture")]
    pub(super) fn click(&self) {
        unsafe { self.button.performClick(None) };
    }

    #[cfg(feature = "fixture")]
    pub(super) fn is_visible(&self) -> bool {
        !self.button.isHidden()
    }
}

impl Drop for ExitFullScreen {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for observer in self.observers.drain(..) {
            let object: &objc2::runtime::AnyObject = observer.as_ref();
            unsafe { center.removeObserver(object) };
        }
        self.button.removeFromSuperview();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Retained<NSWindow>]
    struct ExitTarget;

    impl ExitTarget {
        #[unsafe(method(leaveFullScreen:))]
        fn leave_full_screen(&self, _: Option<&objc2::runtime::AnyObject>) {
            self.ivars().toggleFullScreen(None);
        }
    }
);

impl ExitTarget {
    fn new(mtm: MainThreadMarker, window: Retained<NSWindow>) -> Retained<Self> {
        let target = mtm.alloc::<Self>().set_ivars(window);
        unsafe { msg_send![super(target), init] }
    }
}
