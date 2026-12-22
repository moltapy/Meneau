//! Use the actual desktop view in the headless matrix.
#[path = "../../examples/readonly_preview.rs"]
mod example;

use super::*;
#[test]
fn responsive_panes_themes_and_escape() {
    #[cfg(feature = "window")]
    let _desktop_entry = example::main;
    for width in [840., 899., 900., 1120.] {
        for theme in [Theme::light(), Theme::dark()] {
            let mut h = Harness::new(Size::new(width, 720.), 1., |app| {
                app.set_global(theme);
                example::Preview::default()
            });
            h.window.focus(h.read().focus);
            let scene = h.frame();
            assert!(scene.commands().iter().any(
                |cmd| matches!(cmd,SceneCommand::FillRect{color,..} if *color==theme.background)
            ));
            let tree = h.window.accessibility().unwrap();
            let pane = |name: &str| {
                tree.iter()
                    .find(|n| n.label.as_deref() == Some(name))
                    .unwrap()
                    .rect
            };
            let (files, editor, agent) = (pane("Explorer"), pane("Editor"), pane("Agent"));
            assert!(files.right() <= editor.x);
            if width < 900. {
                assert!(agent.y >= editor.bottom());
            } else {
                assert!(agent.x >= editor.right());
            }
            h.escape();
            assert!(h.read().escaped);
        }
    }
}
