use crate::{
    Rect, Size, SliderPaint,
    core::{Scene, SceneCommand, SceneTextRun},
};

pub(crate) fn truncate(run: &mut SceneTextRun, measure: &mut dyn FnMut(&SceneTextRun) -> Size) {
    let w = run.bounds.width;
    if measure(run).width <= w {
        return;
    }
    let original = run.text.clone();
    let spans = std::mem::take(&mut run.spans);
    // The synthetic ellipsis inherits the base style, even during binary search.
    let prefix = |run: &mut SceneTextRun, end: usize| {
        run.text = format!("{}…", &original[..end]).into();
        run.spans.clear();
        run.spans.extend(
            spans
                .iter()
                .filter(|s| s.range.start < end)
                .cloned()
                .map(|mut s| {
                    s.range.end = s.range.end.min(end);
                    s
                }),
        );
    };
    prefix(run, 0);
    if measure(run).width > w {
        run.text = "".into();
        return;
    }
    let cuts = meneau_text::grapheme_indices(&original)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let (mut lo, mut hi) = (0, cuts.len());
    while lo + 1 < hi {
        let m = (hi + lo) / 2;
        prefix(run, cuts[m]);
        if measure(run).width <= w {
            lo = m
        } else {
            hi = m
        }
    }
    prefix(run, cuts[lo]);
}
pub(crate) fn slider(scene: &mut Scene, b: Rect, p: SliderPaint) {
    let x = b.x + p.inset;
    let y = b.y + b.height / 2.;
    let w = (b.width - p.inset * 2.).max(0.);
    let value = w * p.fraction.clamp(0., 1.);
    let mut fill = |rect, color, r| {
        scene.push(SceneCommand::FillRect {
            rect,
            color,
            radius: [r; 2],
        })
    };
    fill(Rect::new(x, y - 2., w, 4.), p.track, 2.);
    fill(Rect::new(x, y - 2., value, 4.), p.accent, 2.);
    fill(Rect::new(x + value - 5., y - 5., 10., 10.), p.accent, 5.);
}
