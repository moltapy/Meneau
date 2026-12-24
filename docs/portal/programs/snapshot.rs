use meneau::{core::InputKey, prelude::*, test::Session};

fn main() -> Result<(), String> {
    let mut session = Session::new(WindowKey(1), 320, 120);
    let mut region = Region::<u32>::new(RegionId(1), None);
    region
        .project(&mut session.kernel, None, |ui| {
            ui.button("Add").primary().on_click(1)
        })
        .map_err(|e| format!("{e:?}"))?;
    let before = session.snapshot().map_err(|e| format!("{e:?}"))?;
    session.kernel.key(&InputKey::Tab, false);
    let d = session
        .kernel
        .key(&InputKey::Enter, false)
        .ok_or("No focus")?;
    assert_eq!(region.take_action(&session.kernel, &d), Some(1));
    let after = session.snapshot().map_err(|e| format!("{e:?}"))?;
    assert!(after.semantics.contains("focus=true"));
    assert!(before.image.pixels() != after.image.pixels());
    println!("Keyboard activation and focus ring verified");
    Ok(())
}

#[test]
fn keyboard_roundtrip() -> Result<(), String> {
    main()
}
