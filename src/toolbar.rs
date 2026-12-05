use async_channel::Sender;
use objc2::{
    DeclaredClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSImage, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarItem, NSWindow,
    NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSString, ns_string};

#[derive(Clone, Copy)]
pub enum Command {
    Back,
    Forward,
    Reload,
}

impl Command {
    const ITEMS: [Self; 3] = [Self::Back, Self::Forward, Self::Reload];

    fn presentation(self) -> (&'static NSString, &'static NSString) {
        match self {
            Self::Back => (ns_string!("Back"), ns_string!("chevron.backward")),
            Self::Forward => (ns_string!("Forward"), ns_string!("chevron.forward")),
            Self::Reload => (ns_string!("Reload"), ns_string!("arrow.clockwise")),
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

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<Command>]
    pub struct ToolbarDelegate;

    unsafe impl NSObjectProtocol for ToolbarDelegate {}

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
                let _ = self.ivars().try_send(command);
            }
        }
    }
);

impl ToolbarDelegate {
    fn item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let (label, symbol) = Command::from_identifier(id)?.presentation();
        let item = NSToolbarItem::initWithItemIdentifier(self.mtm().alloc(), id);
        item.setLabel(label);
        item.setToolTip(Some(label));
        item.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(symbol, Some(label))
                .as_deref(),
        );
        item.setAutovalidates(false);
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(performMusicWindowCommand:)));
        }
        Some(item)
    }

    pub fn install(window: &NSWindow, sender: Sender<Command>) -> Retained<Self> {
        let mtm = window.mtm();
        let delegate = mtm.alloc::<Self>().set_ivars(sender);
        let delegate: Retained<Self> = unsafe { msg_send![super(delegate), init] };
        let toolbar =
            NSToolbar::initWithIdentifier(mtm.alloc(), ns_string!("Music Window Navigation"));
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
        window.setToolbar(Some(&toolbar));
        delegate
    }
}
