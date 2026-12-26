use meneau::{kernel::MountId, prelude::*, test::Session, theme::Theme};

fn render(theme: Theme, view: impl FnOnce(&ViewBuilder<'_, ()>) -> Node) -> Vec<u8> {
    let mut s = Session::new(WindowKey(1), 320, 100);
    let mut region = Region::new(RegionId(1), None);
    region.set_theme(theme);
    region.project(&mut s.kernel, None, |ui| view(ui)).unwrap();
    s.snapshot().unwrap().image.pixels().to_vec()
}

#[test]
fn equivalent_inline_builders_match_the_legacy_render_in_both_themes() {
    let value = rich!("Hello, ", accent("Meneau!"));
    for t in [Theme::light(), Theme::dark()] {
        let legacy = render(t, |ui| {
            ui.rich_text()
                .span("Hello, ", t.text)
                .span("Meneau!", t.accent)
                .title()
                .build()
        });
        assert_eq!(
            legacy,
            render(t, |ui| ui
                .text("Hello, ")
                .span("Meneau!", t.accent)
                .title()
                .build())
        );
        assert_eq!(
            legacy,
            render(t, |ui| ui.text("Hello, ").accent("Meneau!").title().build())
        );
        assert_eq!(legacy, render(t, |ui| ui.text(&value).title().build()));
        assert_ne!(
            legacy,
            render(t, |ui| ui.text(value.as_str()).title().build())
        );
        let markdown = render(t, |ui| ui.markdown("Hello, **Meneau!**").build());
        assert_eq!(
            markdown,
            render(t, |ui| ui
                .column([ui.text(rich!("Hello, ", bold("Meneau!"))).wrap().build()])
                .gap(t.metrics.gap)
                .full_width()
                .build())
        );
        assert_ne!(
            markdown,
            render(t, |ui| ui.markdown("Hello, Meneau!").build())
        );
    }
}

#[test]
fn markdown_shares_utf8_ranges_and_never_activates_urls() {
    let mut s = Session::new(WindowKey(1), 220, 300);
    let mut region = Region::<()>::new(RegionId(1), None);
    let root = region.project(&mut s.kernel, None, |ui| {
        ui.markdown("你好 **_é🙂_** [文档](https://example.org) ~~旧~~ `id` ![图](a.png)\n\n# Heading\n\n- [x] ok\n- item\n\n> quote\n\n---\n\n    code").build()
    }).unwrap();
    s.snapshot().unwrap();
    let children = &s.kernel.node(root).unwrap().children;
    assert_eq!(children.len(), 7);
    let p = s.kernel.props(children[0]).unwrap();
    assert_eq!(&*p.text, "你好 é🙂 文档 旧 id 图");
    assert!(p.action.is_none());
    let spans = p.spans.as_ref().unwrap();
    assert_eq!(spans.len(), 4);
    assert_eq!(&p.text[spans[0].range.clone()], "é🙂");
    assert_eq!((spans[0].weight, spans[0].italic), (Some(700), Some(true)));
    assert_eq!(&p.text[spans[1].range.clone()], "文档");
    assert_eq!(spans[1].underline, Some(true));
    assert_eq!(spans[2].strikethrough, Some(true));
    assert!(spans[3].background.is_some());
}

#[test]
fn wrapping_and_ellipsis_respect_the_final_width_and_utf8() {
    let mut s = Session::new(WindowKey(1), 200, 480);
    let mut region = Region::<()>::new(RegionId(1), None);
    let root = region
        .project(&mut s.kernel, None, |ui| {
            let content = rich!(bold("Meneau 你好 世界 1234567890 1234567890"));
            ui.column([
                ui.text(content.clone()).width(80).ellipsis().wrap().build(),
                ui.text(content).width(80).wrap().ellipsis().build(),
            ])
            .build()
        })
        .unwrap();
    s.snapshot().unwrap();
    let ids = &s.kernel.node(root).unwrap().children;
    let a = s.kernel.node(ids[0]).unwrap().bounds;
    let b = s.kernel.node(ids[1]).unwrap().bounds;
    assert!(a.height >= 2. * b.height && b.height > 0., "{a:?} {b:?}");
    let scene = s.kernel.scene();
    let run = scene
        .texts()
        .iter()
        .find(|r| r.text.ends_with('…'))
        .unwrap();
    assert_eq!(
        run.spans[0].range,
        0..run.text.strip_suffix('…').unwrap().len()
    );
}

#[test]
fn dynamic_values_merge_ranges_and_keep_untrusted_content_literal() {
    let name = String::from("**Ann**");
    let value = rich!(
        name,
        " ",
        accent(1),
        accent(28),
        muted(""),
        " ",
        italic("a"),
        underline("b"),
        strike("c"),
    );
    assert_eq!(value.as_str(), "**Ann** 128 abc");
    assert_eq!(rich!(bold(name)).as_str(), name);
    let t = Theme::light();
    assert_eq!(
        render(t, |ui| ui.text(value).build()),
        render(t, |ui| {
            ui.text(name)
                .append(" ")
                .accent(128)
                .append(" ")
                .styled("a", SpanStyle::default().italic())
                .styled("b", SpanStyle::default().underline())
                .styled("c", SpanStyle::default().strike())
                .build()
        })
    );
}

#[test]
fn short_commands_preserve_mount_and_fifo_order() {
    let mut q = CommandQueue::new();
    let delay = std::time::Duration::from_millis(40);
    q.copy_text("one");
    q.after(MountId(5), delay, 2);
    q.spawn(MountId(6), async { 3 });
    q.request_focus(WindowKey(9));
    assert!(matches!(q.pop_front(), Some(Command::Clipboard(s)) if s == "one"));
    assert!(matches!(q.pop_front(), Some(Command::Timer(MountId(5), d, 2)) if d == delay));
    assert!(matches!(q.pop_front(), Some(Command::Spawn(MountId(6), _))));
    assert!(matches!(
        q.pop_front(),
        Some(Command::RequestFocus(WindowKey(9)))
    ));
    assert!(q.is_empty());
}

#[test]
fn paint_overrides_keep_measurement_and_font_changes_invalidate_it() {
    let mut s = Session::new(WindowKey(1), 320, 120);
    let mut region = Region::<()>::new(RegionId(1), None);
    let mut project = |style| {
        region
            .project(&mut s.kernel, None, |ui| {
                ui.column([ui.text("Hello ").styled("Meneau", style).build()])
                    .build()
            })
            .unwrap();
        s.present(true).unwrap().trace.diagnostics.text_measurements
    };
    let strong = SpanStyle::default().bold();
    assert!(project(strong) > 0);
    assert_eq!(project(strong.accent().underline()), 0);
    assert!(project(strong.italic()) > 0);
    assert!(project(SpanStyle::default()) > 0);
}

#[test]
fn control_names_follow_visible_text_and_disabled_labels_keep_their_palette() {
    let mut s = Session::new(WindowKey(1), 320, 220);
    let mut region = Region::<()>::new(RegionId(1), None);
    let t = Theme::light();
    region.set_theme(t);
    let root = region
        .project(&mut s.kernel, None, |ui| {
            let label = rich!("Save ", accent(2));
            ui.column([
                ui.button(&label).on_click(()),
                ui.button(&label).disabled(true).build(),
                ui.checkbox(&label, true).build(),
                ui.tree_item(label, 0, None, false).build(),
                ui.badge(42).build(),
            ])
            .build()
        })
        .unwrap();
    s.snapshot().unwrap();
    let ids = &s.kernel.node(root).unwrap().children;
    for &id in &ids[..4] {
        assert_eq!(s.kernel.props(id).unwrap().name.as_deref(), Some("Save 2"));
    }
    let child = |i: usize| {
        s.kernel
            .props(s.kernel.node(ids[i]).unwrap().children[0])
            .unwrap()
    };
    assert_eq!(child(0).spans.as_ref().unwrap()[0].color, Some(t.accent));
    assert_eq!(child(1).ink, t.muted);
    assert!(child(1).spans.as_ref().unwrap()[0].color.is_none());
    assert_eq!(&*child(4).text, "42");
    assert_eq!(
        render(t, |ui| ui
            .rich_text()
            .spans([("fn ", t.accent), ("main", t.text)])
            .build()),
        render(t, |ui| ui.text(rich!(accent("fn "), "main")).build())
    );
}

#[test]
fn dialog_shortcut_keeps_the_original_request_and_single_reply() {
    use meneau::core::{
        DesktopDialogRequest, DesktopDialogResponse, DialogOutcome, DialogRequestId,
    };
    let mut q = CommandQueue::new();
    let token = DialogRequestId::from_raw(3);
    let request = DesktopDialogRequest::PickFile(Default::default());
    q.dialog(WindowKey(1), MountId(2), token, request, |response| {
        matches!(
            response,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Cancelled))
        )
    });
    let Some(Command::Dialog(
        WindowKey(1),
        MountId(2),
        id,
        DesktopDialogRequest::PickFile(_),
        reply,
    )) = q.pop_front()
    else {
        panic!("expected a file dialog");
    };
    assert_eq!(id, token);
    assert!(reply(DesktopDialogResponse::Path(Ok(
        DialogOutcome::Cancelled
    ))));
    assert!(q.is_empty());
}

#[test]
fn desktop_cpu_keeps_inline_weight_local_after_crlf() {
    use meneau::{render::CpuRenderer, text::CosmicTextEngine};
    let mut fonts = CosmicTextEngine::new();
    let mut cpu = CpuRenderer::new(320, 120).unwrap();
    let mut session = Session::new(WindowKey(1), 320, 120);
    let mut region = Region::<()>::new(RegionId(1), None);
    let mut draw = |style| {
        region
            .project(&mut session.kernel, None, |ui| {
                ui.text("first\r\n")
                    .styled("second", style)
                    .font_size(22)
                    .line_height(42)
                    .wrap()
                    .build()
            })
            .unwrap();
        session.present(true);
        cpu.render(&session.kernel.scene(), &mut fonts)
            .unwrap()
            .pixels()
            .to_vec()
    };
    let plain = draw(SpanStyle::default());
    let bold = draw(SpanStyle::default().bold());
    let split = 42 * 320 * 4;
    assert!(plain[..split].iter().any(|pixel| *pixel != 0));
    assert!(plain[..split] == bold[..split]);
    assert!(plain[split..] != bold[split..]);
    assert!(plain == draw(SpanStyle::default()));
}

#[test]
fn borrowed_labels_accept_mutable_input_without_retaining_it() {
    let t = Theme::light();
    let mut title = String::from("Save");
    let mut bytes = String::from("Changes");
    let actual = render(t, |ui| {
        let button = ui.button(&mut title).on_click(());
        let text = ui.text(bytes.as_mut_str()).build();
        title.clear();
        bytes.clear();
        ui.column([button, text]).build()
    });
    let expected = render(t, |ui| {
        ui.column([ui.button("Save").on_click(()), ui.text("Changes").build()])
            .build()
    });
    assert!(actual == expected);
    assert!(title.is_empty() && bytes.is_empty());
}

#[test]
fn button_background_matches_fill_and_preserves_last_call_wins() {
    for t in [Theme::light(), Theme::dark()] {
        let legacy = render(t, |ui| ui.button("Play").fill(t.accent).build());
        let current = render(t, |ui| {
            ui.button("Play").fill(t.panel).background(t.accent).build()
        });
        let reverse = render(t, |ui| {
            ui.button("Play").background(t.panel).fill(t.accent).build()
        });
        assert!(legacy == current && legacy == reverse);
        assert!(legacy != render(t, |ui| ui.button("Play").background(t.panel).build()));
    }
}
