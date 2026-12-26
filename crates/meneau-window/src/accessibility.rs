//! AccessKit accessibility tree conversion and action translation.

use accesskit::{Action, TreeId, TreeInfo, TreeUpdate};
use meneau_core::{
    A11yAction, A11yActionKind, A11yNode, A11yTreeUpdate, AccessibilityLive, AccessibilityRole,
    ElementId, Point, ScrollDirection, ScrollUnit,
};
pub(crate) fn convert_role(role: AccessibilityRole) -> accesskit::Role {
    match role {
        AccessibilityRole::Generic => accesskit::Role::GenericContainer,
        AccessibilityRole::Window => accesskit::Role::Window,
        AccessibilityRole::Group => accesskit::Role::Group,
        AccessibilityRole::Button => accesskit::Role::Button,
        AccessibilityRole::CheckBox => accesskit::Role::CheckBox,
        AccessibilityRole::RadioButton => accesskit::Role::RadioButton,
        AccessibilityRole::RadioGroup => accesskit::Role::RadioGroup,
        AccessibilityRole::Switch => accesskit::Role::Switch,
        AccessibilityRole::Slider => accesskit::Role::Slider,
        AccessibilityRole::ProgressIndicator => accesskit::Role::ProgressIndicator,
        AccessibilityRole::ComboBox => accesskit::Role::ComboBox,
        AccessibilityRole::SpinButton => accesskit::Role::SpinButton,
        AccessibilityRole::TextInput => accesskit::Role::TextInput,
        AccessibilityRole::MultilineTextInput => accesskit::Role::MultilineTextInput,
        AccessibilityRole::List => accesskit::Role::List,
        AccessibilityRole::ListItem => accesskit::Role::ListItem,
        AccessibilityRole::TabList => accesskit::Role::TabList,
        AccessibilityRole::Tab => accesskit::Role::Tab,
        AccessibilityRole::TabPanel => accesskit::Role::TabPanel,
        AccessibilityRole::ScrollView => accesskit::Role::ScrollView,
        AccessibilityRole::ScrollBar => accesskit::Role::ScrollBar,
        AccessibilityRole::Splitter => accesskit::Role::Splitter,
        AccessibilityRole::MenuBar => accesskit::Role::MenuBar,
        AccessibilityRole::Menu => accesskit::Role::Menu,
        AccessibilityRole::MenuItem => accesskit::Role::MenuItem,
        AccessibilityRole::Tree => accesskit::Role::Tree,
        AccessibilityRole::TreeItem => accesskit::Role::TreeItem,
        AccessibilityRole::Grid => accesskit::Role::Grid,
        AccessibilityRole::Row => accesskit::Role::Row,
        AccessibilityRole::ColumnHeader => accesskit::Role::ColumnHeader,
        AccessibilityRole::GridCell => accesskit::Role::GridCell,
        AccessibilityRole::Tooltip => accesskit::Role::Tooltip,
        AccessibilityRole::Dialog => accesskit::Role::Dialog,
        AccessibilityRole::Toolbar => accesskit::Role::Toolbar,
        AccessibilityRole::Label => accesskit::Role::Label,
        AccessibilityRole::Heading => accesskit::Role::Heading,
        AccessibilityRole::Image => accesskit::Role::Image,
        AccessibilityRole::Link => accesskit::Role::Link,
        AccessibilityRole::Status => accesskit::Role::Status,
        AccessibilityRole::Alert => accesskit::Role::Alert,
        // A role this crate does not know about is reported as a container.
        _ => accesskit::Role::GenericContainer,
    }
}

/// Parses a textual control value as a number.
///
/// A screen reader announces "40 of 0 to 100" only when the platform knows
/// that the current value is a number. A value that is not a number, such as
/// "40%" or "on", has no numeric form, and the platform keeps announcing
/// the text.
pub(crate) fn parse_numeric_value(value: &str) -> Option<f64> {
    let number = value.trim().parse::<f64>().ok()?;
    number.is_finite().then_some(number)
}

pub(crate) fn convert_live(live: AccessibilityLive) -> accesskit::Live {
    match live {
        AccessibilityLive::Off => accesskit::Live::Off,
        AccessibilityLive::Polite => accesskit::Live::Polite,
        AccessibilityLive::Assertive => accesskit::Live::Assertive,
        // A live region this crate does not know about is not announced.
        _ => accesskit::Live::Off,
    }
}

pub(crate) fn to_accesskit_node(node: &A11yNode) -> accesskit::Node {
    let mut accessible = accesskit::Node::new(convert_role(node.role));
    if let Some(label) = &node.label {
        accessible.set_label(label.clone());
        if node.role == AccessibilityRole::Label && node.value.is_none() {
            // AccessKit exposes the name of a Label role from its value, not
            // its label, because static text uses the value as its content.
            accessible.set_value(label.clone());
        }
    }
    if let Some(value) = &node.value {
        accessible.set_value(value.clone());
    }
    if let Some(number) = node
        .numeric_value
        .filter(|v| v.is_finite())
        .or_else(|| node.value.as_deref().and_then(parse_numeric_value))
    {
        accessible.set_numeric_value(number);
    }
    if let Some(range) = &node.value_range {
        if range.min.is_finite() {
            accessible.set_min_numeric_value(f64::from(range.min));
        }
        if range.max.is_finite() {
            accessible.set_max_numeric_value(f64::from(range.max));
        }
        if let Some(increment) = range.increment
            && increment.is_finite()
        {
            accessible.set_numeric_value_step(f64::from(increment));
        }
    }
    if let Some(description) = &node.description {
        accessible.set_description(description.clone());
    }
    if let Some(live) = node.live {
        accessible.set_live(convert_live(live));
    }
    accessible.set_bounds(accesskit::Rect::new(
        f64::from(node.rect.x),
        f64::from(node.rect.y),
        f64::from(node.rect.right()),
        f64::from(node.rect.bottom()),
    ));
    if node.focusable && !node.disabled {
        accessible.add_action(Action::Focus);
    }
    if node.clickable && !node.disabled {
        accessible.add_action(Action::Click);
    }
    if matches!(
        node.role,
        AccessibilityRole::SpinButton | AccessibilityRole::Slider
    ) && !node.disabled
    {
        accessible.add_action(Action::Increment);
        accessible.add_action(Action::Decrement);
    }
    if (node.editable
        || (node.value_range.is_some() && node.role != AccessibilityRole::ProgressIndicator))
        && !node.disabled
    {
        accessible.add_action(Action::SetValue);
    }
    if node.modal {
        accessible.set_modal();
    }
    if node.disabled {
        accessible.set_disabled();
    }
    if node.selected {
        accessible.set_selected(true);
    }
    if let Some(checked) = node.checked {
        accessible.set_toggled(checked.into());
    }
    if let Some(expanded) = node.expanded {
        accessible.set_expanded(expanded);
        if !node.disabled {
            accessible.add_action(Action::Expand);
            accessible.add_action(Action::Collapse);
        }
    }
    if let Some(scroll) = node.scroll {
        accessible.set_scroll_x(f64::from(scroll.x));
        accessible.set_scroll_x_min(f64::from(scroll.x_min));
        accessible.set_scroll_x_max(f64::from(scroll.x_max));
        accessible.set_scroll_y(f64::from(scroll.y));
        accessible.set_scroll_y_min(f64::from(scroll.y_min));
        accessible.set_scroll_y_max(f64::from(scroll.y_max));
        if !node.disabled && scroll.can_scroll_x() {
            accessible.add_action(Action::ScrollLeft);
            accessible.add_action(Action::ScrollRight);
        }
        if !node.disabled && scroll.can_scroll_y() {
            accessible.add_action(Action::ScrollUp);
            accessible.add_action(Action::ScrollDown);
        }
        if !node.disabled && (scroll.can_scroll_x() || scroll.can_scroll_y()) {
            accessible.add_action(Action::SetScrollOffset);
        }
    }
    accessible.set_children(
        node.children
            .iter()
            .map(|child| accesskit::NodeId::from(child.id.get()))
            .collect::<Vec<_>>(),
    );
    accessible
}

/// Build a complete AccessKit snapshot from a custom surface, including
/// the transform from application coordinates to physical client pixels.
pub fn surface_update(tree: &meneau_core::A11yTree, scale: f64) -> TreeUpdate {
    let mut native = to_tree_update(&A11yTreeUpdate::full(tree));
    if scale.is_finite()
        && scale > 0.
        && scale != 1.
        && let Some((_, root)) = native
            .nodes
            .iter_mut()
            .find(|(id, _)| id.0 == tree.root.id.get())
    {
        root.set_transform(accesskit::Affine::scale(scale));
    }
    native
}

pub(crate) fn to_tree_update(update: &A11yTreeUpdate<'_>) -> TreeUpdate {
    let nodes = update
        .nodes()
        .iter()
        .map(|node| {
            (
                accesskit::NodeId::from(node.id.get()),
                to_accesskit_node(node),
            )
        })
        .collect();
    TreeUpdate {
        nodes,
        tree: update.is_full().then(|| TreeInfo {
            root: accesskit::NodeId::from(update.root().get()),
            toolkit_name: Some("Meneau".to_string()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        }),
        tree_id: TreeId::ROOT,
        focus: accesskit::NodeId::from(update.focus().get()),
    }
}

/// Translate a native action targeting this window. The owner must validate the target.
pub fn convert_accessibility_action(request: &accesskit::ActionRequest) -> Option<A11yAction> {
    if request.target_tree != TreeId::ROOT {
        return None;
    }
    let unit = match request.data {
        Some(accesskit::ActionData::ScrollUnit(accesskit::ScrollUnit::Page)) => ScrollUnit::Page,
        _ => ScrollUnit::Item,
    };
    let kind = match request.action {
        Action::Click => A11yActionKind::Click,
        Action::Focus => A11yActionKind::Focus,
        Action::Increment => A11yActionKind::Increment,
        Action::Decrement => A11yActionKind::Decrement,
        Action::ScrollLeft => A11yActionKind::Scroll {
            direction: ScrollDirection::Left,
            unit,
        },
        Action::ScrollRight => A11yActionKind::Scroll {
            direction: ScrollDirection::Right,
            unit,
        },
        Action::ScrollUp => A11yActionKind::Scroll {
            direction: ScrollDirection::Up,
            unit,
        },
        Action::ScrollDown => A11yActionKind::Scroll {
            direction: ScrollDirection::Down,
            unit,
        },
        Action::SetScrollOffset => match request.data {
            Some(accesskit::ActionData::SetScrollOffset(position)) => {
                A11yActionKind::SetScrollOffset {
                    position: Point::new(position.x as f32, position.y as f32),
                }
            }
            _ => return None,
        },
        Action::Expand => A11yActionKind::Expand,
        Action::Collapse => A11yActionKind::Collapse,
        Action::SetValue => match request.data {
            Some(accesskit::ActionData::Value(ref value)) => {
                A11yActionKind::SetValue(value.to_string())
            }
            Some(accesskit::ActionData::NumericValue(value)) if value.is_finite() => {
                A11yActionKind::SetNumericValue { value }
            }
            _ => return None,
        },
        _ => return None,
    };
    Some(A11yAction {
        target: ElementId::from_raw(request.target_node.0),
        kind,
    })
}

#[cfg(test)]
mod surface_tests {
    use super::*;
    #[test]
    fn custom_surface_retains_scale_focus_and_action_identity() {
        use meneau_core::{A11yTree, Rect};
        let id = ElementId::from_raw(17);
        let mut root = A11yNode::new(ElementId::ROOT, AccessibilityRole::Window, Rect::default());
        let mut button = A11yNode::new(id, AccessibilityRole::Button, Rect::default());
        button.clickable = true;
        root.children.push(button);
        let tree = A11yTree { root, focus: id };
        let update = surface_update(&tree, 1.5);
        assert_eq!(update.focus.0, 17);
        let root_id = update.tree.unwrap().root;
        let node = update.nodes.iter().find(|(id, _)| *id == root_id).unwrap();
        assert_eq!(node.1.transform(), Some(&accesskit::Affine::scale(1.5)));
        let req = accesskit::ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: update.focus,
            data: None,
        };
        assert_eq!(convert_accessibility_action(&req).unwrap().target, id);
    }
}
