#![cfg(feature = "ui-testing")]
use meneau::{
    prelude::*,
    testing::{TestError, TestOptions, TestSession},
};
use std::{fs, io::Cursor, path::PathBuf};

struct Card(&'static str, Color);
impl View for Card {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .bg(self.1)
            .accessibility(Accessibility::new(AccessibilityRole::Group).label(self.0))
            .into_node()
    }
}
fn options() -> TestOptions {
    TestOptions::new()
        .with_viewport(Size::new(44., 28.))
        .with_report_dir(std::env::temp_dir().join("meneau-html-tests"))
}
fn decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut bits = 0;
    let mut value = 0u32;
    for c in s.bytes().take_while(|b| *b != b'=') {
        let digit = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
            .iter()
            .position(|x| *x == c)
            .unwrap();
        value = (value << 6) | digit as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8);
        }
    }
    out
}
fn inspect(err: TestError) -> (String, PathBuf) {
    let TestError::Assertion {
        report: Ok(path), ..
    } = err
    else {
        panic!("missing report {err:?}")
    };
    let html = fs::read_to_string(&path).unwrap();
    for forbidden in [
        "<script",
        "<iframe",
        "<link ",
        "@import",
        "url(",
        "@font-face",
        "fetch(",
        "XMLHttpRequest",
        "http:",
        "https:",
    ] {
        assert!(!html.contains(forbidden), "{forbidden}");
    }
    for section in [
        "FrameReport",
        "A11yTree diff",
        "SceneCommand diff",
        "DPI",
        "maximum channel error",
        "Pixel diff heatmap",
    ] {
        assert!(html.contains(section));
    }
    let mut count = 0;
    for image in html.split("src=\"").skip(1) {
        let data = image
            .split_once('"')
            .unwrap()
            .0
            .strip_prefix("data:image/png;base64,")
            .unwrap();
        let mut decoder = png::Decoder::new(Cursor::new(decode(data)))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
        let info = decoder.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (44, 28));
        count += 1;
    }
    assert_eq!(count, 3);
    (html, path)
}

#[test]
fn pixel_only_and_semantic_only_failures_embed_three_decodable_pngs() {
    let mut session = TestSession::with_options(options()).unwrap();
    let a = session.mount(Card("label", Color::WHITE)).unwrap();
    let b = session.mount(Card("label", Color::BLACK)).unwrap();
    let c = session
        .mount(Card("<script>&{{heat}}", Color::WHITE))
        .unwrap();
    let baseline = session.snapshot(a).unwrap();
    session.assert_snapshot(a, "unchanged", &baseline).unwrap();
    session
        .assert_semantic_snapshot(b, "same-tree", &baseline)
        .unwrap();
    session
        .assert_visual_snapshot(c, "same-pixels", &baseline)
        .unwrap();
    let (visual, one) = inspect(
        session
            .assert_snapshot(b, "pixel-only", &baseline)
            .unwrap_err(),
    );
    assert!(visual.contains("1232 changed pixels") && visual.contains("0 semantic changes"));
    let (semantic, two) = inspect(
        session
            .assert_snapshot(c, "<script>../unsafe", &baseline)
            .unwrap_err(),
    );
    assert!(
        semantic.contains("0 changed pixels") && semantic.contains("&lt;script&gt;&amp;{{heat}}")
    );
    assert_eq!(one.parent(), two.parent());
    if let Some(dir) = std::env::var_os("MENEAU_M3_REPORT_DIR") {
        let dir = PathBuf::from(dir);
        fs::copy(&one, dir.join("01-pixel-only.html")).unwrap();
        fs::copy(&two, dir.join("02-semantic-only.html")).unwrap();
    }
    fs::remove_file(one).unwrap();
    fs::remove_file(two).unwrap();
}

#[test]
fn report_io_failure_preserves_the_assertion() {
    let options = options();
    let blocked = std::env::temp_dir().join(format!("meneau-{}-blocked", options.run_id));
    fs::write(&blocked, b"file").unwrap();
    let mut session = TestSession::with_options(options.with_report_dir(blocked.clone())).unwrap();
    let id = session.mount(Card("one", Color::BLACK)).unwrap();
    let other = session.mount(Card("two", Color::BLACK)).unwrap();
    let baseline = session.snapshot(id).unwrap();
    let error = session.assert_snapshot(other, "io", &baseline).unwrap_err();
    assert!(
        matches!(error,TestError::Assertion{reason,report:Err(_)} if reason.contains("1 semantic changes"))
    );
    fs::remove_file(blocked).unwrap();
}

#[test]
fn thin_snapshots_cannot_create_an_oversized_diff_canvas() {
    let session = |viewport| TestSession::with_options(options().with_viewport(viewport)).unwrap();
    let mut wide = session(Size::new(16384., 1.));
    let mut tall = session(Size::new(1., 16384.));
    let w = wide.mount(Card("wide", Color::BLACK)).unwrap();
    let h = tall.mount(Card("tall", Color::WHITE)).unwrap();
    let error = tall
        .assert_snapshot(h, "oversized", &wide.snapshot(w).unwrap())
        .unwrap_err();
    assert!(matches!(error, TestError::CheckFailed(s) if s.contains("diff canvas 16384x16384")));
}
