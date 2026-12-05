use std::cell::RefCell;

use async_channel::Sender;
use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{NSObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSImage, NSTitlebarSeparatorStyle, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode,
    NSToolbarItem, NSToolbarItemValidation, NSWindow, NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSString, ns_string};
use objc2_web_kit::WKWebView;

#[derive(Clone, Copy)]
pub enum Command {
    Back,
    Forward,
    Reload,
    WebsiteData,
}

impl Command {
    const ITEMS: [Self; 4] = [Self::Back, Self::Forward, Self::Reload, Self::WebsiteData];

    fn presentation(self) -> (&'static NSString, &'static NSString) {
        match self {
            Self::Back => (ns_string!("Back"), ns_string!("chevron.backward")),
            Self::Forward => (ns_string!("Forward"), ns_string!("chevron.forward")),
            Self::Reload => (ns_string!("Reload"), ns_string!("arrow.clockwise")),
            Self::WebsiteData => (ns_string!("Website Data"), ns_string!("internaldrive")),
        }
    }

    fn from_identifier(id: &NSString) -> Option<Self> {
        Self::ITEMS
            .into_iter()
            .find(|item| id.isEqualToString(item.presentation().0))
    }

    fn identifiers() -> Retained<NSArray<NSString>> {
        NSArray::from_slice(&Self::ITEMS.map(|item| item.presentation().0))
    }
}

pub(crate) struct ToolbarState {
    commands: Sender<Command>,
    history: RefCell<Option<Weak<WKWebView>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ToolbarState]
    pub(crate) struct ToolbarDelegate;

    unsafe impl NSObjectProtocol for ToolbarDelegate {}

    unsafe impl NSToolbarItemValidation for ToolbarDelegate {
        #[unsafe(method(validateToolbarItem:))]
        fn validate_item(&self, item: &NSToolbarItem) -> bool {
            let view = self.ivars().history.borrow().as_ref().and_then(Weak::load);
            match Command::from_identifier(&item.itemIdentifier()) {
                Some(Command::Reload | Command::WebsiteData) => true,
                Some(Command::Back) => view.is_some_and(|view| unsafe { view.canGoBack() }),
                Some(Command::Forward) => view.is_some_and(|view| unsafe { view.canGoForward() }),
                None => false,
            }
        }
    }

    unsafe impl NSToolbarDelegate for ToolbarDelegate {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn default_items(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            Command::identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed_items(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            Command::identifiers()
        }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn make_item(
            &self,
            _: &NSToolbar,
            id: &NSString,
            _: bool,
        ) -> Option<Retained<NSToolbarItem>> {
            self.item(id)
        }
    }

    impl ToolbarDelegate {
        #[unsafe(method(performMusicWindowCommand:))]
        fn perform(&self, item: &NSToolbarItem) {
            if let Some(command) = Command::from_identifier(&item.itemIdentifier()) {
                let _ = self.ivars().commands.try_send(command);
            }
        }
    }
);

impl ToolbarDelegate {
    pub fn set_history_source(&self, view: Weak<WKWebView>) {
        self.ivars().history.replace(Some(view));
    }

    fn item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let (label, symbol) = Command::from_identifier(id)?.presentation();
        let item = NSToolbarItem::initWithItemIdentifier(self.mtm().alloc(), id);
        item.setLabel(label);
        item.setToolTip(Some(label));
        item.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(symbol, Some(label))
                .as_deref(),
        );
        item.setBordered(true);
        item.setEnabled(matches!(
            Command::from_identifier(id),
            Some(Command::Reload | Command::WebsiteData)
        ));
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(performMusicWindowCommand:)));
        }
        Some(item)
    }

    pub fn install(window: &NSWindow, sender: Sender<Command>) -> Retained<Self> {
        let mtm = window.mtm();
        let delegate = mtm.alloc::<Self>().set_ivars(ToolbarState {
            commands: sender,
            history: RefCell::default(),
        });
        let delegate: Retained<Self> = unsafe { msg_send![super(delegate), init] };
        let toolbar =
            NSToolbar::initWithIdentifier(mtm.alloc(), ns_string!("Music Window Navigation"));
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
        window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        window.setToolbar(Some(&toolbar));
        delegate
    }
}

pub fn is_visible(window: &NSWindow) -> bool {
    window.toolbar().is_some_and(|toolbar| {
        toolbar.isVisible()
            && toolbar.visibleItems().is_some_and(|items| {
                items.count() == Command::ITEMS.len()
                    && items.iter().zip(Command::ITEMS).all(|(item, command)| {
                        item.itemIdentifier()
                            .isEqualToString(command.presentation().0)
                            && item.image().is_some()
                            && item.target().is_some()
                            && item.action().is_some()
                    })
            })
    })
}

#[cfg(feature = "fixture")]
pub fn perform_item(window: &NSWindow, label: &str) -> Option<bool> {
    use objc2_app_kit::NSApplication;

    let label = NSString::from_str(label);
    let item = window
        .toolbar()?
        .items()
        .iter()
        .find(|item| item.itemIdentifier().isEqualToString(&label))?;
    let action = item.action()?;
    let target = item.target()?;
    item.validate();
    if !item.isEnabled() {
        return Some(false);
    }
    Some(unsafe {
        NSApplication::sharedApplication(window.mtm()).sendAction_to_from(
            action,
            Some(&target),
            Some(&item),
        )
    })
}
