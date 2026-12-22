use meneau_core::{Element, Length, TransformOrigin};

#[test]
fn invalid_lengths_resolve_to_zero() {
    assert_eq!(Length::px(f32::NAN).resolve(100.0), Some(0.0));
    assert_eq!(Length::px(f32::INFINITY).resolve(100.0), Some(0.0));
    assert_eq!(Length::px(-4.0).resolve(100.0), Some(0.0));
    assert_eq!(Length::percent(f32::NAN).resolve(100.0), Some(0.0));
}

#[test]
fn lengths_compare_by_the_value_they_resolve_to() {
    assert_eq!(Length::px(f32::NAN), Length::px(f32::NAN));
    assert_eq!(Length::px(f32::NAN), Length::px(0.0));
    assert_eq!(Length::px(f32::INFINITY), Length::px(0.0));
    assert_eq!(Length::px(-4.0), Length::px(0.0));
    assert_eq!(Length::percent(f32::NAN), Length::percent(0.0));
    assert_ne!(Length::px(10.0), Length::px(20.0));
    assert_ne!(Length::px(10.0), Length::Auto);
    assert_ne!(Length::percent(0.5), Length::px(0.5));
}

#[test]
fn a_style_with_a_nan_length_does_not_look_changed() {
    let mut left = Element::container();
    left.style.width = Length::px(f32::NAN);
    left.style.min_height = Length::percent(f32::NAN);

    let mut right = Element::container();
    right.style.width = Length::px(f32::NAN);
    right.style.min_height = Length::percent(f32::NAN);

    assert_eq!(left.style, right.style);
}

#[test]
fn a_transform_origin_compares_by_the_origin_it_applies() {
    let left = TransformOrigin {
        x: f32::NAN,
        y: 0.5,
    };
    let right = TransformOrigin {
        x: f32::NAN,
        y: 0.5,
    };
    assert_eq!(left, right);
    assert_eq!(left, TransformOrigin { x: 0.0, y: 0.5 });
    assert_ne!(left, TransformOrigin { x: 0.5, y: 0.5 });
}
