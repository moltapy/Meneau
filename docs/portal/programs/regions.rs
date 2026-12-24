use meneau::prelude::*;

fn main() {
    let mut k = Kernel::new(WindowKey(1), Size::new(420., 140.));
    let mut region = Region::<()>::new(RegionId(1), None);
    let mut calls = 0;
    for revision in [1, 1, 2] {
        region
            .project(&mut k, Some(DataVersion(revision)), |ui| {
                calls += 1;
                ui.text(&format!("Version {revision}")).build()
            })
            .expect("live region");
        if let Some(frame) = k.prepare_frame() {
            k.acknowledge_frame(frame.token);
        }
    }
    assert_eq!(calls, 2);
    println!("Two projections for three requests");
}

#[test]
fn identical_revision_skips_view() {
    main()
}
