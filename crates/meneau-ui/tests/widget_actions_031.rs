//! Integration tests for 0.3.1 view-bound `UiAction` widget & editor bindings,
//! legacy closure backward-compatibility, and `bind_model_event` rebuild deduplication.

use meneau_core::{
    ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point, PointerButton, PointerContact,
    PointerEvent, PointerId, ScrollDelta, Size,
};
use meneau_ui::runtime::{
    AnyView, AppContext, DataGrid, DataGridColumn, DataGridEvent, DataGridModel, DataGridRow,
    Entity, IntoNode, MenuBar, MenuBarEvent, MenuBarItem, MenuBarModel, MenuItemSpec, MenuModel,
    MonospaceEstimateMeasurer, Node, RadioGroupModel, RadioOption, ScrollChange, ScrollViewModel,
    SelectChange, SelectModel, SelectOption, SharedString, SliderModel, SpinBoxModel,
    SplitDirection, SplitResize, SplitterModel, TabBarModel, TabSpec, Toolbar, ToolbarEvent,
    ToolbarItem, ToolbarModel, Tree, TreeEvent, TreeItem, TreeModel, Ui, View, WindowContext,
    data_grid, div, menu_bar, radio, radio_group, scroll_view, select, slider, spin_box, splitter,
    switch, tab_bar, text, toolbar, tree,
};

#[cfg(feature = "editing")]
use meneau_ui::runtime::{
    ControlledTextArea, DocumentKey, EditIntent, ImeUpdate, KeyDownEvent, PendingEdit,
    ProjectionSpec, TextAreaEvent, TextAreaModel, TextFieldModel, TextSnapshot, ViewKey, text_area,
    text_field,
};

fn click(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32) {
    for ev in [
        PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        window.dispatch_input(InputEvent::Pointer(ev), cx);
    }
}

fn key_down(window: &mut WindowContext, cx: &mut AppContext, key: InputKey, modifiers: Modifiers) {
    window.dispatch_input(
        InputEvent::Key {
            key,
            state: KeyState::Pressed,
            modifiers,
            repeat: false,
        },
        cx,
    );
}

#[test]
fn basic_and_navigation_controls_update_view_directly_via_ui_action_and_preserve_legacy() {
    struct FormView {
        slider_model: Entity<SliderModel>,
        spin_model: Entity<SpinBoxModel>,
        select_model: Entity<SelectModel>,
        radio_group_model: Entity<RadioGroupModel>,
        tab_model: Entity<TabBarModel>,
        last_slider: Option<f32>,
        last_spin: Option<f64>,
        last_select: Option<SelectChange>,
        last_radio_group: Option<usize>,
        radio_clicks: usize,
        switch_checked: bool,
        last_tab: Option<usize>,
        last_tab_closed: Option<usize>,
        legacy_slider_ok: bool,
    }

    impl View for FormView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            // Also verify legacy closure type inference remains 100% intact.
            let _legacy_check = slider(&self.slider_model).on_change(|_val, _w, _cx| {});
            let _legacy_select = select(&self.select_model).on_change(|_idx, _val, _w, _cx| {});

            div()
                .size_full()
                .flex_col()
                .child(
                    slider(&self.slider_model)
                        .w(200.0)
                        .on_change_action(ui.action_with(|this, val: &f32, tx| {
                            this.last_slider = Some(*val);
                            this.legacy_slider_ok = true;
                            tx.notify();
                        })),
                )
                .child(spin_box(&self.spin_model).on_change_action(ui.action_with(
                    |this, val: &f64, tx| {
                        this.last_spin = Some(*val);
                        tx.notify();
                    },
                )))
                .child(
                    select(&self.select_model)
                        .option(SelectOption::new("alpha", "Alpha Label"))
                        .option(SelectOption::new("beta", "Beta Label"))
                        .on_change_action(ui.action_with(|this, change: &SelectChange, tx| {
                            this.last_select = Some(change.clone());
                            tx.notify();
                        })),
                )
                .child(
                    radio_group(&self.radio_group_model)
                        .option(RadioOption::new("One"))
                        .option(RadioOption::new("Two"))
                        .on_change_action(ui.action_with(|this, idx: &usize, tx| {
                            this.last_radio_group = Some(*idx);
                            tx.notify();
                        })),
                )
                .child(
                    radio("Standalone", false).on_click_action(ui.action(|this, tx| {
                        this.radio_clicks += 1;
                        tx.notify();
                    })),
                )
                .child(
                    switch("Toggle", self.switch_checked).on_change_action(ui.action_with(
                        |this, next: &bool, tx| {
                            this.switch_checked = *next;
                            tx.notify();
                        },
                    )),
                )
                .child(
                    tab_bar(&self.tab_model)
                        .tab(TabSpec::new("First").id("t0").closable(true))
                        .tab(TabSpec::new("Second").id("t1").closable(true))
                        .on_select_action(ui.action_with(|this, idx: &usize, tx| {
                            this.last_tab = Some(*idx);
                            tx.notify();
                        }))
                        .on_close_action(ui.action_with(|this, idx: &usize, tx| {
                            this.last_tab_closed = Some(*idx);
                            tx.notify();
                        })),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(400.0, 500.0), 1.0);
    let slider_model = cx.new_entity(|ecx| SliderModel::new(0.0, 0.0, 100.0, ecx));
    let spin_model =
        cx.new_entity(|ecx| SpinBoxModel::new(10.0, 0.0, 100.0, ecx).with_step(2.0, ecx));
    let select_model = cx.new_entity(|ecx| SelectModel::new(Some(0), ecx));
    let radio_group_model = cx.new_entity(|ecx| RadioGroupModel::new(Some(0), ecx));
    let tab_model = cx.new_entity(|ecx| TabBarModel::new(0, ecx));

    let slider_focus = slider_model.read(&cx).unwrap().focus_id();
    let spin_focus = spin_model.read(&cx).unwrap().focus_id();
    let select_focus = select_model.read(&cx).unwrap().focus_id();
    let rg_focus = radio_group_model.read(&cx).unwrap().focus_id();
    let tab_focus = tab_model.read(&cx).unwrap().focus_id();

    let form = cx.new_entity(|_| FormView {
        slider_model,
        spin_model,
        select_model,
        radio_group_model,
        tab_model,
        last_slider: None,
        last_spin: None,
        last_select: None,
        last_radio_group: None,
        radio_clicks: 0,
        switch_checked: false,
        last_tab: None,
        last_tab_closed: None,
        legacy_slider_ok: false,
    });
    let root = AnyView::from_view(form.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // 1. Slider keyboard ArrowRight -> updates View directly via on_change_action!
    window.focus(slider_focus);
    key_down(&mut window, &mut cx, InputKey::ArrowRight, Modifiers::NONE);
    assert!(form.read(&cx).unwrap().last_slider.unwrap_or(0.0) > 0.0);

    // 2. SpinBox keyboard ArrowUp -> +2.0 -> 12.0!
    window.focus(spin_focus);
    key_down(&mut window, &mut cx, InputKey::ArrowUp, Modifiers::NONE);
    assert_eq!(form.read(&cx).unwrap().last_spin, Some(12.0));

    // 3. Select keyboard open + ArrowDown + Enter -> SelectChange { index: 1, value: "beta" }!
    window.focus(select_focus);
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    let f_open = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_open.token);
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(
        form.read(&cx).unwrap().last_select,
        Some(SelectChange::new(1, "beta"))
    );

    // 4. RadioGroup ArrowDown -> index 1.
    let f_after_sel =
        window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_after_sel.token);
    window.focus(rg_focus);
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    assert_eq!(form.read(&cx).unwrap().last_radio_group, Some(1));

    // 5. TabBar ArrowRight -> on_select_action(1), Ctrl+W -> on_close_action(1).
    window.focus(tab_focus);
    key_down(&mut window, &mut cx, InputKey::ArrowRight, Modifiers::NONE);
    assert_eq!(form.read(&cx).unwrap().last_tab, Some(1));
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('w'),
        Modifiers::PRIMARY,
    );
    assert_eq!(form.read(&cx).unwrap().last_tab_closed, Some(1));
}

#[test]
fn model_event_bindings_deduplicate_across_rebuilds_and_clean_up_on_unmount() {
    struct ExplorerView {
        mounted: bool,
        generation: usize,
        tree_model: Entity<TreeModel>,
        splitter_model: Entity<SplitterModel>,
        scroll_model: Entity<ScrollViewModel>,
        tree_events: Vec<TreeEvent>,
        split_events: Vec<SplitResize>,
        scroll_events: Vec<ScrollChange>,
    }

    impl View for ExplorerView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let mut root = div()
                .size_full()
                .child(text(format!("gen={}", self.generation)));
            if self.mounted {
                root =
                    root.child(tree(&self.tree_model).key("tree").h(80.0).on_event(
                        ui.action_with(|this, ev: &TreeEvent, _| {
                            this.tree_events.push(ev.clone());
                        }),
                    ))
                    .child(
                        splitter(&self.splitter_model, div().size_full(), div().size_full())
                            .direction(SplitDirection::Horizontal)
                            .key("split")
                            .h(60.0)
                            .on_resize(ui.action_with(|this, ev: &SplitResize, _| {
                                this.split_events.push(*ev);
                            })),
                    )
                    .child(
                        scroll_view(&self.scroll_model)
                            .key("scroll")
                            .w(120.0)
                            .h(60.0)
                            .child(div().w(120.0).h(300.0))
                            .on_scroll_change(ui.action_with(|this, ev: &ScrollChange, _| {
                                this.scroll_events.push(*ev);
                            })),
                    );
            }
            root.into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(300.0, 260.0), 1.0);
    let tree_model = cx.new_entity(|ecx| {
        TreeModel::new(
            vec![
                TreeItem::new("root", "Root")
                    .expandable(true)
                    .expanded(true),
                TreeItem::new("leaf", "Leaf").depth(1),
            ],
            ecx,
        )
    });
    let splitter_model = cx.new_entity(|ecx| SplitterModel::new(0.5, ecx));
    let scroll_model = cx.new_entity(ScrollViewModel::new);

    let view = cx.new_entity(|_| ExplorerView {
        mounted: true,
        generation: 0,
        tree_model: tree_model.clone(),
        splitter_model: splitter_model.clone(),
        scroll_model: scroll_model.clone(),
        tree_events: Vec::new(),
        split_events: Vec::new(),
        scroll_events: Vec::new(),
    });
    let root = AnyView::from_view(view.clone());

    let rebuilds = if cfg!(miri) { 24 } else { 1_000 };
    for i in 0..rebuilds {
        view.update(&mut cx, |v, ecx| {
            v.generation = i;
            ecx.notify();
        });
        let frame = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.acknowledge_frame(&mut cx, frame.token);
    }

    // Trigger one Tree selection, one Splitter ratio change, and one wheel scroll.
    // Each MUST fire its UiAction callback EXACTLY ONCE (not 1,000 times)!
    let tree_focus = tree_model.read(&cx).unwrap().focus_id();
    window.focus(tree_focus);
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    assert_eq!(view.read(&cx).unwrap().tree_events.len(), 1);

    splitter_model.update(&mut cx, |m, ecx| {
        m.set_ratio(0.65, ecx);
    });
    assert_eq!(view.read(&cx).unwrap().split_events.len(), 1);
    assert!((view.read(&cx).unwrap().split_events[0].ratio - 0.65).abs() < 1e-4);

    // Move cursor over scroll_view (y around 170) and wheel scroll.
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(40.0, 180.0),
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -24.0 }),
        &mut cx,
    );
    assert_eq!(view.read(&cx).unwrap().scroll_events.len(), 1);
    assert!(view.read(&cx).unwrap().scroll_events[0].offset.y > 0.0);

    // Unmount widgets -> subsequent model emissions must NOT fire stale subscriptions!
    view.update(&mut cx, |v, ecx| {
        v.mounted = false;
        ecx.notify();
    });
    let f_unmount = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_unmount.token);

    splitter_model.update(&mut cx, |m, ecx| {
        m.set_ratio(0.3, ecx);
    });
    assert_eq!(view.read(&cx).unwrap().split_events.len(), 1);
}

#[cfg(feature = "editing")]
#[test]
fn text_field_and_text_area_actions_handle_ime_and_key_interception() {
    struct EditorView {
        field: Entity<TextFieldModel>,
        area: Entity<TextAreaModel>,
        field_changes: Vec<SharedString>,
        field_submits: Vec<SharedString>,
        area_changes: Vec<SharedString>,
        area_events: usize,
        enter_intercepts: usize,
    }

    impl View for EditorView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_col()
                .child(
                    text_field(&self.field)
                        .key("tf")
                        .w(240.0)
                        .on_change_action(ui.action_with(|this, text: &SharedString, _| {
                            this.field_changes.push(text.clone());
                        }))
                        .on_submit_action(ui.action_with(|this, text: &SharedString, _| {
                            this.field_submits.push(text.clone());
                        })),
                )
                .child(
                    text_area(&self.area)
                        .key("ta")
                        .w(240.0)
                        .h(120.0)
                        .on_change_action(ui.action_with(|this, text: &SharedString, _| {
                            this.area_changes.push(text.clone());
                        }))
                        .on_event(ui.action_with(|this, ev: &TextAreaEvent, _| {
                            if matches!(ev, TextAreaEvent::Changed(_)) {
                                this.area_events += 1;
                            }
                        }))
                        .on_key_intercept_action(ui.action_with(|this, ev: &KeyDownEvent, tx| {
                            if ev.key == InputKey::Enter && !ev.modifiers.shift {
                                this.enter_intercepts += 1;
                                let _ = tx.prevent_default();
                            }
                        })),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(300.0, 220.0), 1.0);
    let field = cx.new_entity(|ecx| TextFieldModel::new("", ecx));
    let area = cx.new_entity(|ecx| TextAreaModel::new("hello", ecx));
    let field_focus = field.read(&cx).unwrap().focus_id();
    let area_focus = area.read(&cx).unwrap().focus_id();

    let view = cx.new_entity(|_| EditorView {
        field,
        area: area.clone(),
        field_changes: Vec::new(),
        field_submits: Vec::new(),
        area_changes: Vec::new(),
        area_events: 0,
        enter_intercepts: 0,
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // 1. TextField IME preedit must NOT trigger on_change_action or on_submit_action; Commit DOES!
    window.focus(field_focus);
    window.dispatch_ime(ImeUpdate::Enabled, &mut cx);
    window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        },
        &mut cx,
    );
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert!(view.read(&cx).unwrap().field_changes.is_empty());
    assert!(view.read(&cx).unwrap().field_submits.is_empty());

    window.dispatch_ime(
        ImeUpdate::Preedit {
            text: String::new(),
            cursor: None,
        },
        &mut cx,
    );
    window.dispatch_ime(ImeUpdate::Commit("你好".into()), &mut cx);
    assert_eq!(
        view.read(&cx).unwrap().field_changes,
        vec![SharedString::from("你好")]
    );
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(
        view.read(&cx).unwrap().field_submits,
        vec![SharedString::from("你好")]
    );

    // 2. TextArea plain Enter is intercepted by on_key_intercept_action (`tx.prevent_default()`),
    // so NO newline is inserted! Shift+Enter is not prevented and inserts a newline!
    window.focus(area_focus);
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(view.read(&cx).unwrap().enter_intercepts, 1);
    assert!(!area.read(&cx).unwrap().text().contains('\n'));

    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::SHIFT);
    assert!(area.read(&cx).unwrap().text().contains('\n'));
    assert_eq!(view.read(&cx).unwrap().area_changes.len(), 1);
    assert_eq!(view.read(&cx).unwrap().area_events, 1);

    let _ = click;
}

#[test]
fn public_widget_and_handle_types_preserve_send_and_sync_auto_traits() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<Tree>();
    assert_send_sync::<DataGrid>();
    assert_send_sync::<MenuBar>();
    assert_send_sync::<Toolbar>();

    assert_send_sync::<Entity<TreeModel>>();
    assert_send_sync::<Entity<DataGridModel>>();
    assert_send_sync::<Entity<MenuBarModel>>();
    assert_send_sync::<Entity<ToolbarModel>>();

    assert_send_sync::<TreeModel>();
    assert_send_sync::<DataGridModel>();
    assert_send_sync::<ToolbarModel>();
    assert_send_sync::<MenuModel>();
    assert_send_sync::<ScrollViewModel>();
    assert_send_sync::<SliderModel>();
    assert_send_sync::<SpinBoxModel>();
    assert_send_sync::<SelectModel>();
    assert_send_sync::<RadioGroupModel>();
    assert_send_sync::<SplitterModel>();
    assert_send_sync::<TabBarModel>();

    #[cfg(feature = "editing")]
    {
        assert_send_sync::<ControlledTextArea>();
        assert_send_sync::<Entity<TextAreaModel>>();
        assert_send_sync::<TextAreaModel>();
        assert_send_sync::<TextFieldModel>();
    }
}

#[test]
fn bound_widgets_support_builder_chaining_after_on_event() {
    struct ChainedView {
        tree_model: Entity<TreeModel>,
        grid_model: Entity<DataGridModel>,
        bar_model: Entity<MenuBarModel>,
        toolbar_model: Entity<ToolbarModel>,
        tree_events: Vec<TreeEvent>,
        grid_events: Vec<DataGridEvent>,
        bar_events: Vec<MenuBarEvent>,
        toolbar_events: Vec<ToolbarEvent>,
    }

    impl View for ChainedView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_col()
                .child(
                    menu_bar(&self.bar_model)
                        .on_event(ui.action_with(|this, ev: &MenuBarEvent, _| {
                            this.bar_events.push(ev.clone());
                        }))
                        .key("mb")
                        .label("Menus")
                        .z_index(95),
                )
                .child(
                    toolbar(&self.toolbar_model)
                        .on_event(ui.action_with(|this, ev: &ToolbarEvent, _| {
                            this.toolbar_events.push(ev.clone());
                        }))
                        .key("tb")
                        .label("Tools")
                        .vertical(),
                )
                .child(
                    tree(&self.tree_model)
                        .on_event(ui.action_with(|this, ev: &TreeEvent, _| {
                            this.tree_events.push(ev.clone());
                        }))
                        .key("t")
                        .label("Tree")
                        .indent(14.0)
                        .w_full()
                        .h(60.0),
                )
                .child(
                    data_grid(&self.grid_model)
                        .on_event(ui.action_with(|this, ev: &DataGridEvent, _| {
                            this.grid_events.push(ev.clone());
                        }))
                        .key("g")
                        .label("Grid")
                        .row_height(28.0)
                        .size_full(),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(360.0, 320.0), 1.0);
    let tree_model = cx.new_entity(|ecx| TreeModel::new(vec![TreeItem::new("a", "Alpha")], ecx));
    let grid_model = cx.new_entity(|ecx| {
        DataGridModel::new(
            vec![DataGridColumn::new("Name")],
            vec![DataGridRow::new("r0", vec!["Row0".into()])],
            ecx,
        )
    });
    let bar_model = cx.new_entity(|ecx| {
        MenuBarModel::new(
            vec![MenuBarItem::new(
                "file",
                "File",
                vec![MenuItemSpec::item("Open").id("file.open")],
            )],
            ecx,
        )
    });
    let toolbar_model =
        cx.new_entity(|ecx| ToolbarModel::new(vec![ToolbarItem::new("run", "Run")], ecx));

    let view = cx.new_entity(|_| ChainedView {
        tree_model: tree_model.clone(),
        grid_model: grid_model.clone(),
        bar_model: bar_model.clone(),
        toolbar_model: toolbar_model.clone(),
        tree_events: Vec::new(),
        grid_events: Vec::new(),
        bar_events: Vec::new(),
        toolbar_events: Vec::new(),
    });
    let root = AnyView::from_view(view.clone());
    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    tree_model.update(&mut cx, |m, ecx| {
        m.select(0, ecx);
    });
    grid_model.update(&mut cx, |m, ecx| {
        m.select(0, ecx);
    });
    bar_model.update(&mut cx, |m, ecx| {
        m.activate_item(0, "file.open", ecx);
    });
    toolbar_model.update(&mut cx, |m, ecx| {
        m.activate(0, ecx);
    });

    let state = view.read(&cx).unwrap();
    assert_eq!(state.tree_events, vec![TreeEvent::Selected("a".into())]);
    assert_eq!(state.grid_events, vec![DataGridEvent::Selected(0)]);
    assert_eq!(
        state.bar_events,
        vec![MenuBarEvent::Selected {
            menu: 0,
            item: "file.open".into(),
        }]
    );
    assert_eq!(
        state.toolbar_events,
        vec![ToolbarEvent::Activated("run".into())]
    );
}

#[cfg(feature = "editing")]
#[test]
fn bound_controlled_text_area_renders_directly_and_via_element() {
    struct SingleLineDoc(String, u64);
    impl TextSnapshot for SingleLineDoc {
        fn document_key(&self) -> DocumentKey {
            DocumentKey(7)
        }
        fn revision(&self) -> u64 {
            self.1
        }
        fn line_count(&self) -> usize {
            1
        }
        fn read_lines(&self, lines: std::ops::Range<usize>) -> Option<(usize, String)> {
            (lines == (0..1)).then(|| (0, self.0.clone()))
        }
    }

    struct ControlledView {
        direct: ControlledTextArea,
        customized: ControlledTextArea,
        requests: Vec<PendingEdit>,
    }

    impl View for ControlledView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_col()
                .child(
                    self.direct
                        .on_event(ui.action_with(|this, ev: &TextAreaEvent, _| {
                            if let TextAreaEvent::EditRequested(pending) = ev {
                                this.requests.push(pending.clone());
                            }
                        })),
                )
                .child(
                    self.customized
                        .on_event(ui.action_with(|this, ev: &TextAreaEvent, _| {
                            if let TextAreaEvent::EditRequested(pending) = ev {
                                this.requests.push(pending.clone());
                            }
                        }))
                        .element()
                        .key("ctrl-area")
                        .w(240.0)
                        .h(80.0),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(300.0, 220.0), 1.0);
    let snap = SingleLineDoc("abc".into(), 1);
    let direct = ControlledTextArea::new(
        &snap,
        ProjectionSpec {
            view: ViewKey(1),
            lines: 0..1,
            selection: meneau_text::TextSelection::caret(3),
        },
        &mut cx,
    )
    .unwrap();
    let customized = ControlledTextArea::new(
        &snap,
        ProjectionSpec {
            view: ViewKey(2),
            lines: 0..1,
            selection: meneau_text::TextSelection::caret(3),
        },
        &mut cx,
    )
    .unwrap();

    let view = cx.new_entity(|_| ControlledView {
        direct: direct.clone(),
        customized: customized.clone(),
        requests: Vec::new(),
    });
    let root = AnyView::from_view(view.clone());
    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    direct.replace(3..3, "!", &mut cx).unwrap();
    customized.replace(0..0, ">", &mut cx).unwrap();

    let reqs = &view.read(&cx).unwrap().requests;
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[0].request.intent,
        EditIntent::ReplaceRange {
            range: 3..3,
            text: "!".into(),
        }
    );
    assert_eq!(
        reqs[1].request.intent,
        EditIntent::ReplaceRange {
            range: 0..0,
            text: ">".into(),
        }
    );
}
