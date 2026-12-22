use meneau_core::Color;
use meneau_theme::{ColorVision, Theme, ThemeMode, ThemeToken};

const ALL: [ColorVision; 4] = [
    ColorVision::Protanopia,
    ColorVision::Deuteranopia,
    ColorVision::Tritanopia,
    ColorVision::Achromatopsia,
];

#[test]
fn simulation_preserves_alpha_and_neutral_gray() {
    for vision in ALL {
        for value in [0_u8, 1, 17, 64, 128, 200, 254, 255] {
            let color = Color::rgba(value, value, value, 91);
            let simulated = vision.simulate(color);
            assert_eq!(simulated.a, 91, "{vision:?}");
            assert_eq!(simulated.r, simulated.g, "{vision:?} {value}");
            assert_eq!(simulated.g, simulated.b, "{vision:?} {value}");
        }
    }
}

#[test]
fn white_and_black_are_stable() {
    for vision in ALL {
        assert_eq!(vision.simulate(Color::WHITE), Color::WHITE, "{vision:?}");
        assert_eq!(vision.simulate(Color::BLACK), Color::BLACK, "{vision:?}");
    }
}

#[test]
fn standard_matrices_match_reference_red_and_blue_results() {
    assert_eq!(
        ColorVision::Protanopia.simulate(Color::rgb(255, 0, 0)),
        Color::rgb(109, 95, 0)
    );
    assert_eq!(
        ColorVision::Deuteranopia.simulate(Color::rgb(255, 0, 0)),
        Color::rgb(163, 144, 0)
    );
    assert_eq!(
        ColorVision::Tritanopia.simulate(Color::rgb(0, 0, 255)),
        Color::rgb(0, 107, 150)
    );
    assert_eq!(
        ColorVision::Achromatopsia.simulate(Color::rgb(255, 0, 0)),
        Color::rgb(127, 127, 127)
    );
}

#[test]
fn deficiencies_produce_distinct_results() {
    let red = Color::rgb(255, 0, 0);
    let protanopia = ColorVision::Protanopia.simulate(red);
    let deuteranopia = ColorVision::Deuteranopia.simulate(red);
    let tritanopia = ColorVision::Tritanopia.simulate(red);
    assert_ne!(protanopia, deuteranopia);
    assert_ne!(protanopia, tritanopia);
    assert_ne!(deuteranopia, tritanopia);
}

#[test]
fn theme_simulation_preserves_metadata_and_alpha() {
    let theme = Theme::dark();
    let simulated = theme.simulated(ColorVision::Deuteranopia);
    assert_eq!(simulated.mode(), ThemeMode::Dark);
    assert_eq!(simulated.contrast(), theme.contrast());
    for token in ThemeToken::ALL {
        assert_eq!(simulated.color(token).a, theme.color(token).a, "{token}");
    }
    assert_ne!(simulated.accent, theme.accent);
}
