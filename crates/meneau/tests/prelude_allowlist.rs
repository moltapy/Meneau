//! Compiled unchanged in independent workspaces without dev-feature unification.
use meneau::prelude::*;
use std::any::TypeId;

macro_rules! canonical {
    ($($name:ident $(<$arg:ty>)?),+) => {
        $({
            let _: fn($name $(<$arg>)?) -> meneau::$name $(<$arg>)? = |value| value;
            let _: fn(meneau::$name $(<$arg>)?) -> meneau::runtime::$name $(<$arg>)? =
                |value| value;
            assert_eq!(
                TypeId::of::<$name $(<$arg>)?>(),
                TypeId::of::<meneau::$name $(<$arg>)?>(),
                stringify!($name)
            );
            assert_eq!(
                TypeId::of::<meneau::$name $(<$arg>)?>(),
                TypeId::of::<meneau::runtime::$name $(<$arg>)?>(),
                stringify!($name)
            );
        })+
    };
}

#[test]
fn facade_and_prelude_share_runtime_types() {
    canonical!(
        Task<()>,
        Task<u64>,
        ScrollView,
        Dock,
        Markdown,
        Menu,
        RichText,
        Select,
        Splitter,
        TabBar,
        Entity<()>,
        WeakEntity<()>,
        Popover,
        Tooltip,
        SelectOption,
        Node
    );
    #[cfg(feature = "ui-editing")]
    canonical!(TextArea, TextField);
}

#[test]
fn frame_diagnostics_share_core_identities() {
    assert_eq!(
        TypeId::of::<FrameReport>(),
        TypeId::of::<meneau::core::FrameReport>()
    );
    assert_eq!(
        TypeId::of::<PaintSlotId>(),
        TypeId::of::<meneau::PaintSlotId>()
    );
    assert_eq!(
        TypeId::of::<FallbackReason>(),
        TypeId::of::<meneau::FallbackReason>()
    );
}

#[test]
fn readonly_view_and_action_are_in_the_prelude() {
    struct Counter(u32);
    impl View for Counter {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .child(text(self.0.to_string()))
                .on_activate(ui.action(|model, tx| {
                    model.0 += 1;
                    tx.notify();
                }))
                .into_node()
        }
    }
    let _: fn(Entity<Counter>) -> AnyView = AnyView::from_view;
}
