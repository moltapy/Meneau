//! Render the control finder with the same software renderer as a headless test.
use meneau::{
    core::{Color, ImageData, ImageFit},
    prelude::*,
    render::CpuRenderer,
    test::{Session, Snapshot},
    text::CosmicTextEngine,
    theme::Theme,
    widgets::VirtualListSource,
};
use std::path::Path;

struct Entries;

impl VirtualListSource<()> for Entries {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn item_key(&self, i: usize) -> u64 {
        i as u64
    }
    fn summary(&self, i: usize) -> Option<String> {
        Some(format!("Record  {:06}", i + 1))
    }
    fn project_item(&self, i: usize, ui: &mut ViewBuilder<'_, ()>) -> Node {
        ui.list_item(&self.summary(i).unwrap(), i == 8451)
            .on_click(())
    }
}

fn landscape() -> ImageData {
    let mut pixels = Vec::new();
    for y in 0i32..104 {
        for x in 0i32..174 {
            let rgb = if y > 52 + (x - 118).abs() / 2 {
                [46, 47, 121]
            } else if y > 42 + (x - 57).abs() * 2 / 3 {
                [94, 88, 202]
            } else if (x - 118).pow(2) + (y - 32).pow(2) < 225 {
                [255, 225, 157]
            } else {
                [137 + y as u8, 164 + y as u8 / 3, 247]
            };
            pixels.extend(rgb);
            pixels.push(255);
        }
    }
    ImageData::from_rgba8(174, 104, pixels).unwrap()
}

// Each match arm is also the code displayed beside its preview.
fn sample(name: &str, ui: &mut ViewBuilder<'_, ()>) -> Node {
    let t = ui.theme();
    match name {
        "button" => ui
            .button("Create project")
            .primary()
            .height(42)
            .padding_x(21)
            .rounded(11)
            .on_click(()),
        "icon_button" => ui
            .row([
                ui.icon_button(Icon::Minus, "Remove").on_click(()),
                ui.icon_button(Icon::Add, "Add").primary().on_click(()),
                ui.icon_button(Icon::Check, "Confirm").on_click(()),
            ])
            .gap(10)
            .build(),
        "toolbar" => ui
            .toolbar(
                "Playback",
                [
                    ui.icon_button(Icon::Previous, "Previous")
                        .ghost()
                        .on_click(()),
                    ui.icon_button(Icon::Play, "Play")
                        .primary()
                        .rounded_full()
                        .on_click(()),
                    ui.icon_button(Icon::Next, "Next").ghost().on_click(()),
                ],
            )
            .padding(8)
            .gap(12)
            .rounded(16)
            .background(t.panel)
            .build(),
        "link" => ui
            .link("Read documentation")
            .icon(Icon::ChevronRight)
            .on_click(()),
        "checkbox" => ui
            .column([
                ui.checkbox("Notifications", true).on_click(()),
                ui.checkbox("Weekly summary", false).on_click(()),
            ])
            .build(),
        "switch" => ui.switch("Auto save", true).on_click(()),
        "radio_group" => ui
            .radio_group([
                ui.radio("Light", true).on_click(()),
                ui.radio("Dark", false).on_click(()),
            ])
            .gap(8)
            .build(),
        "radio" => ui.radio("Recommended", true).on_click(()),
        "slider" => ui
            .slider(0.65)
            .width(190)
            .name("Opacity")
            .on_value_change(|_| ()),
        "tabs" => ui
            .tabs([
                ui.tab("Design", true).on_click(()),
                ui.tab("Code", false).on_click(()),
                ui.tab("Run", false).on_click(()),
            ])
            .build(),
        "tab" => ui.tab("Overview", true).on_click(()),
        "text" => ui
            .column([
                ui.text("Typography")
                    .font_size(25)
                    .bold()
                    .line_height(36)
                    .build(),
                ui.text("Body and caption").color(t.muted).build(),
            ])
            .gap(4)
            .build(),
        "rich_text" => ui
            .rich_text()
            .span("Hello, ", t.text)
            .span("Meneau!", t.accent)
            .font_size(23)
            .line_height(32)
            .bold()
            .build(),
        "icon" => ui
            .row(
                [Icon::Add, Icon::Play, Icon::Check, Icon::Close]
                    .map(|icon| ui.icon(icon, 24, t.accent).build()),
            )
            .gap(16)
            .build(),
        "image" => ui.image(&landscape(), ImageFit::Cover).rounded(12).build(),
        "badge" => ui
            .row([
                ui.badge("New").build(),
                ui.badge("Beta").build(),
                ui.badge("12").build(),
            ])
            .gap(8)
            .build(),
        "progress" => ui
            .column([
                ui.text("Uploading   72%").semibold().build(),
                ui.progress(0.72).name("Upload").build(),
            ])
            .width(184)
            .gap(12)
            .build(),
        "tooltip" => ui
            .column([
                ui.tooltip("Add a layer").padding(10).build(),
                ui.icon_button(Icon::Add, "Add").primary().on_click(()),
            ])
            .gap(6)
            .align_center()
            .build(),
        "toast" => ui.toast("Changes saved").padding(16).rounded(12).build(),
        "row" => ui
            .row([t.accent, t.selected, t.accent].map(|c| {
                ui.panel()
                    .width(48)
                    .height(64)
                    .background(c)
                    .rounded(8)
                    .build()
            }))
            .gap(8)
            .build(),
        "column" => ui
            .column([t.accent, t.selected, t.accent].map(|c| {
                ui.panel()
                    .width(130)
                    .height(22)
                    .background(c)
                    .rounded(6)
                    .build()
            }))
            .gap(8)
            .build(),
        "grid" => ui
            .grid(
                3,
                (0..6).map(|i| {
                    ui.panel()
                        .background(if i % 2 == 0 { t.accent } else { t.selected })
                        .height(39)
                        .rounded(7)
                        .build()
                }),
            )
            .gap(7)
            .width(170)
            .build(),
        "layers" => ui
            .layers([
                ui.panel()
                    .width(144)
                    .height(88)
                    .background(t.selected)
                    .rounded(12)
                    .build(),
                ui.row([ui.button("Overlay").primary().build()])
                    .align_center()
                    .justify_center()
                    .build(),
            ])
            .build(),
        "panel" => ui
            .panel()
            .width(166)
            .height(92)
            .background(t.selected)
            .rounded(15)
            .build(),
        "spacer" => ui
            .row([
                ui.text("Files").semibold().build(),
                ui.spacer(),
                ui.icon_button(Icon::Add, "Add").primary().on_click(()),
            ])
            .align_center()
            .width(200)
            .build(),
        "divider" => ui
            .column([
                ui.text("Account").build(),
                ui.divider(),
                ui.text("Privacy").build(),
            ])
            .width(178)
            .gap(12)
            .build(),
        "list" => ui
            .list(&["Inbox", "Drafts", "Archive"], 0..3, |i, label| {
                ui.list_item(label, i == 0).on_click(())
            })
            .width(190)
            .build(),
        "list_item" => ui
            .list_item("Favorites", true)
            .icon(Icon::Check)
            .width(180)
            .on_click(()),
        "virtual_list" => {
            let rows = ui.virtual_list(&Entries, 8450, 3, 0);
            ui.column([rows]).width(196).build()
        }
        "tree_view" => ui
            .tree_view(0..3, |i| {
                ui.tree_item(
                    ["src", "lib.rs", "main.rs"][i],
                    u16::from(i != 0),
                    (i == 0).then_some(true),
                    i == 1,
                )
                .on_click(())
            })
            .width(170)
            .build(),
        "tree_item" => ui
            .tree_item("Components", 0, Some(false), true)
            .width(180)
            .rounded(8)
            .on_click(()),
        "table" => {
            let grid = ui.table(&["Name", "Size"], 2).build(
                |i| i as u64,
                |r, c| {
                    ui.text([["main.rs", "8 KB"], ["lib.rs", "2 KB"]][r][c])
                        .build()
                },
                |_| (),
            );
            ui.column([grid]).width(220).build()
        }
        "data_grid" => ui
            .data_grid(
                3,
                0..3,
                |i| i as u64,
                |r, c| {
                    ui.text(&format!("{}{}", (b'A' + c as u8) as char, r + 1))
                        .build()
                },
            )
            .gap(8)
            .width(198)
            .padding(12)
            .background(t.panel)
            .rounded(10)
            .build(),
        "menu_button" => ui.menu_button("Actions", false).primary().on_click(()),
        "menu" => ui
            .menu([
                ui.menu_item("New file").icon(Icon::Add).on_click(()),
                ui.menu_item("Close tab").icon(Icon::Close).on_click(()),
            ])
            .width(178)
            .padding(8)
            .gap(4)
            .build(),
        "menu_item" => ui
            .menu_item("New window")
            .icon(Icon::Add)
            .width(174)
            .on_click(()),
        "select" => ui.select("English", false).width(156).on_click(()),
        "list_box" => ui
            .list_box([
                ui.option("Compact", true).on_click(()),
                ui.option("Comfortable", false).on_click(()),
            ])
            .width(182)
            .padding(8)
            .gap(4)
            .build(),
        "option" => ui.option("Automatic", true).width(172).on_click(()),
        "popover" => ui
            .popover([
                ui.text("Share project").semibold().build(),
                ui.link("Copy link").on_click(()),
            ])
            .padding(14)
            .width(175)
            .build(),
        "backdrop" => {
            let message = ui
                .popover([ui.text("Please wait…").build()])
                .padding(16)
                .build();
            ui.backdrop(message).build()
        }
        "dialog" => ui
            .dialog(
                "Save changes",
                [
                    ui.text("Save changes?").semibold().build(),
                    ui.row([
                        ui.button("Cancel").ghost().on_click(()),
                        ui.button("Save").primary().on_click(()),
                    ])
                    .gap(8)
                    .build(),
                ],
            )
            .gap(14)
            .padding(16)
            .build(),
        _ => panic!("Missing preview for {name}"),
    }
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .ok_or("Supply a directory and one or more widget names")?;
    for name in args {
        for (mode, mut theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let bg = if mode == "light" {
                theme.accent = Color::rgba(82, 73, 216, 255);
                theme.selected = Color::rgba(224, 224, 255, 255);
                theme.on_selected = Color::rgba(60, 50, 177, 255);
                Color::rgba(245, 246, 252, 255)
            } else {
                theme.accent = Color::rgba(170, 164, 255, 255);
                theme.on_accent = Color::rgb(28, 23, 73);
                theme.panel = Color::rgb(42, 49, 74);
                theme.selected = Color::rgba(55, 52, 107, 255);
                theme.on_selected = Color::rgba(220, 219, 255, 255);
                Color::rgba(27, 32, 51, 255)
            };
            let mut session = Session::new(WindowKey(1), 288, 154);
            let mut region = Region::<()>::new(RegionId(1), None);
            region.set_theme(theme);
            region
                .project(&mut session.kernel, None, |ui| {
                    let node = sample(&name, ui);
                    ui.row([node])
                        .full_width()
                        .full_height()
                        .align_center()
                        .justify_center()
                        .background(bg)
                        .build()
                })
                .map_err(|e| format!("{name}: {e:?}"))?;
            // Reference snapshots omit image commands. Use the desktop CPU renderer for this scene.
            let snapshot = if name == "image" {
                session.present(true);
                let mut cpu = CpuRenderer::new(288, 154).map_err(|e| e.to_string())?;
                let image = cpu
                    .render(&session.kernel.scene(), &mut CosmicTextEngine::new_empty())
                    .map_err(|e| e.to_string())?;
                Snapshot {
                    image,
                    semantics: session.kernel.semantic_snapshot(),
                }
            } else {
                session.snapshot().map_err(|e| format!("{name}: {e:?}"))?
            };
            snapshot
                .save_png(Path::new(&dir).join(format!("control-{name}-{mode}.png")))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
