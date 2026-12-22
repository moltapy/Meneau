//! Render both website previews to a supplied output directory.
use meneau_core::Size;
use meneau_render::CpuRenderer;
use meneau_text::CosmicTextEngine;
use meneau_theme::Theme;
use meneau_ui::runtime::*;
use std::{error::Error, fs, path::PathBuf};

struct Notebook(Entity<TextAreaModel>);

impl View for Notebook {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let t = ui.theme();
        let pref_row = |label: &'static str, checked: bool| {
            div()
                .w_full()
                .h(48.)
                .flex_row()
                .items_center()
                .justify_between()
                .child(text(label).size(26.).color(t.text))
                .child(switch("", checked))
        };

        let header = div()
            .w_full()
            .h(48.)
            .flex_row()
            .items_center()
            .justify_between()
            .child(text("Meneau   /   Notebook").size(36.).color(t.text))
            .child(text("Drafts    /    04").size(26.).color(t.muted));

        let sidebar = div()
            .w(384.)
            .h(444.)
            .p(36.)
            .flex_col()
            .bg(t.panel)
            .rounded(20.)
            .child(text("Preferences").size(30.).color(t.text))
            .child(div().h(32.))
            .child(pref_row("Auto save", true))
            .child(div().h(20.))
            .child(pref_row("Wrap lines", true))
            .child(div().h(20.))
            .child(pref_row("Show guides", false))
            .child(div().flex_1())
            .child(text("Writing goal     68%").size(24.).color(t.muted))
            .child(div().h(14.))
            .child(
                progress(0.68)
                    .w(312.)
                    .h(10.)
                    .track_color(t.border)
                    .fill_color(t.accent),
            );

        let editor = div().w(660.).h(444.).p(32.).bg(t.panel).rounded(20.).child(
            text_area(&self.0)
                .key("notes")
                .font_size(32.)
                .sans_serif()
                .w_full()
                .h_full()
                .line_numbers(false)
                .highlight_active_line(false)
                .soft_wrap(true)
                .bg(t.panel)
                .border_color(t.panel)
                .focus_ring_color(t.panel),
        );

        div()
            .size_full()
            .flex_col()
            .p(40.)
            .gap(28.)
            .bg(t.background)
            .child(header)
            .child(div().flex_row().gap(28.).child(sidebar).child(editor))
            .into_node()
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("provide an output directory")?,
    );
    fs::create_dir_all(&dir)?;
    let mut fonts = CosmicTextEngine::new();
    for (name, t) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let mut app = AppContext::new();
        app.set_global(t);
        let model = app.new_entity(|cx| {
            TextAreaModel::new(
                "Field notes    /    Day 04\n\nThe last ferry leaves at dusk.\nFrom the upper deck, we watch\nthe city lights switch on, one\nwindow at a time.",
                cx,
            )
        });
        let mut win = WindowContext::new(Size::new(1152., 600.), 1.);
        if let Some(area) = model.read(&app) {
            win.focus(area.focus_id());
        }
        let root = AnyView::from_view(app.new_entity(|_| Notebook(model)));
        let scene = win.render_root(&root, &mut app, &mut fonts);
        let mut renderer = CpuRenderer::new(1152, 600)?;
        let image = renderer.render(&scene, &mut fonts)?;
        let mut ppm = b"P6\n1152 600\n255\n".to_vec();
        for pixel in image.pixels().as_chunks::<4>().0 {
            ppm.extend_from_slice(&pixel[..3]);
        }
        fs::write(dir.join(format!("{name}.ppm")), ppm)?;
    }
    Ok(())
}
