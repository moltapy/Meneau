//! Pin canonical runtime identities. External consumers run this exact test file
//! without the facade's dev-dependencies or workspace feature unification.
use meneau::prelude::*;
use std::any::TypeId;

fn assert_same_type<T: 'static, U: 'static>() {
    assert_eq!(TypeId::of::<T>(), TypeId::of::<U>());
}

#[test]
fn entity_is_the_runtime_handle() {
    let _: fn(Entity<()>) -> meneau::runtime::Entity<()> = |value| value;
    assert_same_type::<Entity<()>, meneau::runtime::Entity<()>>();
}

#[test]
fn task_is_the_runtime_handle() {
    let _: fn(Task<()>) -> meneau::runtime::Task<()> = |value| value;
    assert_same_type::<Task<()>, meneau::runtime::Task<()>>();
    assert_same_type::<Task<u64>, meneau::ui::Task<u64>>();
}

macro_rules! runtime_widget {
    ($test:ident, $name:ident) => {
        #[test]
        fn $test() {
            let _: fn($name) -> meneau::runtime::$name = |value| value;
            assert_same_type::<$name, meneau::runtime::$name>();
            assert_same_type::<$name, meneau::ui::$name>();
        }
    };
}

runtime_widget!(scroll_view, ScrollView);
runtime_widget!(dock, Dock);
runtime_widget!(markdown, Markdown);
runtime_widget!(menu, Menu);
runtime_widget!(rich_text, RichText);
runtime_widget!(select, Select);
runtime_widget!(splitter, Splitter);
runtime_widget!(tab_bar, TabBar);
runtime_widget!(radio, Radio);
runtime_widget!(radio_group, RadioGroup);
runtime_widget!(switch, Switch);
runtime_widget!(slider, Slider);
runtime_widget!(spin_box, SpinBox);
runtime_widget!(progress, Progress);
runtime_widget!(dialog, Dialog);
runtime_widget!(toast, Toast);
runtime_widget!(data_grid, DataGrid);
runtime_widget!(tree, Tree);
runtime_widget!(inspector, Inspector);
runtime_widget!(menu_bar, MenuBar);
runtime_widget!(toolbar, Toolbar);
runtime_widget!(command_palette, CommandPalette);
#[cfg(feature = "ui-editing")]
runtime_widget!(text_area, TextArea);
#[cfg(feature = "ui-editing")]
runtime_widget!(text_field, TextField);

#[test]
fn external_consumers_can_construct_non_exhaustive_input_events() {
    let pos = Point::new(10.0, 20.0);
    let down = MouseDownEvent::new(
        pos,
        PointerButton::Left,
        ClickCount::SINGLE,
        Modifiers::NONE,
    );
    let mv = MouseMoveEvent::new(pos, Modifiers::NONE);
    let up = MouseUpEvent::new(pos, PointerButton::Left, Modifiers::NONE);
    let click = ClickEvent::new(
        pos,
        PointerButton::Left,
        ClickCount::SINGLE,
        Modifiers::NONE,
    );
    let scroll = ScrollEvent::new(pos, ScrollDelta::Lines { x: 0.0, y: 1.0 }, Modifiers::NONE);
    let key_down = KeyDownEvent::new(InputKey::Enter, Modifiers::NONE, false);
    let key_up = KeyUpEvent::new(InputKey::Enter, Modifiers::NONE);
    let text = TextInputEvent::new("hello");
    assert_eq!(down.position, pos);
    assert_eq!(mv.position, pos);
    assert_eq!(up.button, PointerButton::Left);
    assert_eq!(click.click_count, ClickCount::SINGLE);
    assert_eq!(scroll.position, pos);
    assert_eq!(key_down.key, InputKey::Enter);
    assert_eq!(key_up.key, InputKey::Enter);
    assert_eq!(text.text, "hello");
}
