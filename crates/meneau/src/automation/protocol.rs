use super::*;
#[cfg(feature = "window")]
use crate::runtime::SemanticDriver;
use crate::{
    runtime::{DriveError, DriveReceipt, Locator, ResolvedNode, SemanticAction, SemanticSnapshot},
    testing::TestError,
};
use meneau_core::{
    AccessibilityRole, Damage, ElementId, FallbackReason, FrameReport, Rect, ScrollDelta,
};

/// Current wire version of the local JSON-RPC automation protocol.
pub(super) const PROTOCOL_VERSION: u32 = 1;

const METHODS: &[&str] = &[
    "protocol_info",
    "query_semantic_tree",
    "find",
    "click",
    "type_ime",
    "scroll",
    "key_chord",
    "assert_text",
    "assert_frame_report",
    "screenshot_png",
];

pub(super) enum Host<'a> {
    Test(&'a mut TestSession, TestWindowId),
    #[cfg(feature = "window")]
    Desktop(
        &'a mut crate::runtime::WindowContext,
        &'a mut crate::runtime::AppContext,
        &'a FrameReport,
    ),
}
pub(super) enum Reply {
    Ready(Value),
    /// Action requested a frame; the host stamps the final `delivery` phase
    /// (`"committed"`, `"unchanged"`, or `"presented"`) once the frame settles.
    AfterFrame(u64),
    Screenshot,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(super) enum Fault {
    ParseError = -32700,
    InvalidRequest = -32600,
    MethodNotFound = -32601,
    InvalidParams = -32602,
    InternalError = -32603,
    Unauthorized = -32001,
    WindowClosed = -32002,
    NotFound = -32003,
    Ambiguous = -32004,
    StaleNode = -32005,
    NotActionable = -32006,
    Timeout = -32007,
    QueueFull = -32008,
    AssertionFailed = -32009,
}
impl Fault {
    const fn message(self) -> &'static str {
        match self {
            Self::ParseError => "ParseError",
            Self::InvalidRequest => "InvalidRequest",
            Self::MethodNotFound => "MethodNotFound",
            Self::InvalidParams => "InvalidParams",
            Self::InternalError => "InternalError",
            Self::Unauthorized => "Unauthorized",
            Self::WindowClosed => "WindowClosed",
            Self::NotFound => "NotFound",
            Self::Ambiguous => "Ambiguous",
            Self::StaleNode => "StaleNode",
            Self::NotActionable => "NotActionable",
            Self::Timeout => "Timeout",
            Self::QueueFull => "QueueFull",
            Self::AssertionFailed => "AssertionFailed",
        }
    }
}
impl From<DriveError> for Fault {
    fn from(e: DriveError) -> Self {
        match e {
            DriveError::NotFound => Self::NotFound,
            DriveError::Ambiguous => Self::Ambiguous,
            DriveError::StaleNode => Self::StaleNode,
            DriveError::NotActionable => Self::NotActionable,
            _ => Self::InternalError,
        }
    }
}
impl From<TestError> for Fault {
    fn from(e: TestError) -> Self {
        match e {
            TestError::Drive(e) => e.into(),
            TestError::WindowClosed => Self::WindowClosed,
            _ => Self::InternalError,
        }
    }
}
impl Host<'_> {
    fn tree(&self) -> Result<SemanticSnapshot, Fault> {
        Ok(match self {
            Self::Test(s, w) => s.query_semantic_tree(*w)?,
            #[cfg(feature = "window")]
            Self::Desktop(w, ..) => w.query_semantic_tree()?,
        })
    }
    fn key(&self, id: ElementId) -> Option<&str> {
        match self {
            Self::Test(s, w) => s.semantic_key(*w, id),
            #[cfg(feature = "window")]
            Self::Desktop(w, ..) => w.semantic_key(id),
        }
    }
    fn resolve(&self, locator: &Locator) -> Result<ResolvedNode, Fault> {
        Ok(match self {
            Self::Test(s, w) => s.resolve(*w, locator)?,
            #[cfg(feature = "window")]
            Self::Desktop(w, ..) => w.resolve(locator)?,
        })
    }
    fn drive(&mut self, action: SemanticAction) -> Result<DriveReceipt, Fault> {
        Ok(match self {
            Self::Test(s, w) => s.drive(*w, action)?,
            #[cfg(feature = "window")]
            Self::Desktop(w, app, _) => w.drive(action, app)?,
        })
    }
    fn host_kind(&self) -> &'static str {
        match self {
            Self::Test(..) => "headless",
            #[cfg(feature = "window")]
            Self::Desktop(..) => "desktop",
        }
    }
    fn delivery_phases(&self) -> &'static [&'static str] {
        match self {
            Self::Test(..) => &["dispatched", "committed"],
            #[cfg(feature = "window")]
            Self::Desktop(..) => &["dispatched", "unchanged", "presented"],
        }
    }
    fn report(&self) -> Result<&FrameReport, Fault> {
        Ok(match self {
            Self::Test(s, w) => s.frame_report(*w)?,
            #[cfg(feature = "window")]
            Self::Desktop(_, _, r) => r,
        })
    }
}

pub(super) fn response(request: &Value, answer: Result<Value, Fault>) -> Value {
    let id = match &request["id"] {
        v @ (Value::String(_) | Value::Number(_)) => v,
        _ => &Value::Null,
    };
    match answer {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(error) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":error as i32,"message":error.message()}})
        }
    }
}
pub(super) fn validate(request: &Value) -> Result<&str, Fault> {
    if request["jsonrpc"] != "2.0"
        || !matches!(request["id"], Value::Number(_) | Value::String(_))
        || request
            .as_object()
            .is_some_and(|o| o.keys().any(|key| key.eq_ignore_ascii_case("origin")))
    {
        return Err(Fault::InvalidRequest);
    }
    request["method"].as_str().ok_or(Fault::InvalidRequest)
}
pub(super) fn png_value(bytes: &[u8]) -> Value {
    json!({"png":crate::verification::base64(bytes)})
}
pub(super) fn action_receipt(generation: u64, delivery: &'static str) -> Value {
    json!({"generation": generation, "committed": true, "delivery": delivery})
}
fn bounds(r: Rect) -> Value {
    json!({"x":r.x,"y":r.y,"width":r.width,"height":r.height})
}
fn node_value(n: &ResolvedNode) -> Value {
    json!({
        "generation": n.generation,
        "key": n.key,
        "role": role_name(n.role),
        "name": n.name,
        "value": n.value,
        "bounds": bounds(n.bounds),
        "disabled": n.disabled
    })
}

const ROLE_NAMES: &[(AccessibilityRole, &str)] = {
    use AccessibilityRole::*;
    &[
        (Generic, "Generic"),
        (Window, "Window"),
        (Group, "Group"),
        (Button, "Button"),
        (CheckBox, "CheckBox"),
        (RadioButton, "RadioButton"),
        (RadioGroup, "RadioGroup"),
        (Switch, "Switch"),
        (Slider, "Slider"),
        (ProgressIndicator, "ProgressIndicator"),
        (ComboBox, "ComboBox"),
        (SpinButton, "SpinButton"),
        (TextInput, "TextInput"),
        (MultilineTextInput, "MultilineTextInput"),
        (List, "List"),
        (ListItem, "ListItem"),
        (TabList, "TabList"),
        (Tab, "Tab"),
        (TabPanel, "TabPanel"),
        (ScrollView, "ScrollView"),
        (ScrollBar, "ScrollBar"),
        (Splitter, "Splitter"),
        (MenuBar, "MenuBar"),
        (Menu, "Menu"),
        (MenuItem, "MenuItem"),
        (Tree, "Tree"),
        (TreeItem, "TreeItem"),
        (Grid, "Grid"),
        (Row, "Row"),
        (ColumnHeader, "ColumnHeader"),
        (GridCell, "GridCell"),
        (Tooltip, "Tooltip"),
        (Dialog, "Dialog"),
        (Toolbar, "Toolbar"),
        (Label, "Label"),
        (Heading, "Heading"),
        (Image, "Image"),
        (Link, "Link"),
        (Status, "Status"),
        (Alert, "Alert"),
    ]
};

fn role_name(role: AccessibilityRole) -> &'static str {
    for &(candidate, name) in ROLE_NAMES {
        if candidate == role {
            return name;
        }
    }
    "Unknown"
}

fn role(s: &str) -> Result<AccessibilityRole, Fault> {
    ROLE_NAMES
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(s))
        .map(|&(role, _)| role)
        .ok_or(Fault::InvalidParams)
}

fn fallback_name(reason: FallbackReason) -> &'static str {
    match reason {
        FallbackReason::InitialMount => "InitialMount",
        FallbackReason::StructureChanged => "StructureChanged",
        FallbackReason::LayoutChanged => "LayoutChanged",
        FallbackReason::TextChanged => "TextChanged",
        FallbackReason::SemanticsChanged => "SemanticsChanged",
        FallbackReason::UnsupportedBinding => "UnsupportedBinding",
        FallbackReason::EnvironmentChanged => "EnvironmentChanged",
        FallbackReason::InteractionChanged => "InteractionChanged",
        FallbackReason::ExplicitInvalidation => "ExplicitInvalidation",
        FallbackReason::StalePaintSlot => "StalePaintSlot",
        FallbackReason::InvalidPatch => "InvalidPatch",
        FallbackReason::DeferredOverflow => "DeferredOverflow",
        FallbackReason::InvalidDependency => "InvalidDependency",
        _ => "Unknown",
    }
}

fn damage_value(damage: &Damage) -> Value {
    match damage {
        Damage::None => json!({"kind": "none"}),
        Damage::Full => json!({"kind": "full"}),
        Damage::Partial(rects) => json!({
            "kind": "partial",
            "rects": rects.iter().copied().map(bounds).collect::<Vec<_>>(),
        }),
        _ => json!({"kind": "unknown"}),
    }
}

fn locator(p: &Value) -> Result<Locator, Fault> {
    match (p.get("key"), p.get("role")) {
        (Some(Value::String(s)), None) if !s.is_empty() => Ok(Locator::Key(s.clone())),
        (None, Some(Value::String(s))) => Ok(Locator::Role {
            role: role(s)?,
            name: p
                .get("name")
                .map(|v| v.as_str().map(str::to_owned).ok_or(Fault::InvalidParams))
                .transpose()?,
        }),
        _ => Err(Fault::InvalidParams),
    }
}
fn report(r: &FrameReport) -> Value {
    json!({
        "views_rebuilt": r.views_rebuilt,
        "nodes_laid_out": r.nodes_laid_out,
        "layout_passes": r.layout_passes,
        "text_lines_shaped": r.text_lines_shaped,
        "paint_slots_changed": r.paint_slots_changed,
        "scene_bytes_copied": r.scene_bytes_copied,
        "full_scene_clones": r.full_scene_clones,
        "fallback": r.fallback.map(fallback_name),
        "damage": damage_value(&r.damage)
    })
}
fn delta(p: &Value) -> Result<ScrollDelta, Fault> {
    let xy = |name: &str| -> Result<f32, Fault> {
        let Some(v) = p.get(name) else { return Ok(0.) };
        let n = v.as_f64().ok_or(Fault::InvalidParams)? as f32;
        n.is_finite().then_some(n).ok_or(Fault::InvalidParams)
    };
    let (x, y) = (xy("x")?, xy("y")?);
    if x == 0. && y == 0. {
        return Err(Fault::InvalidParams);
    }
    Ok(ScrollDelta::Pixels { x, y })
}

pub(super) fn execute(host: &mut Host<'_>, request: &Value) -> Result<Reply, Fault> {
    let method = validate(request)?;
    let p = &request["params"];
    if !p.is_object() && !p.is_null() {
        return Err(Fault::InvalidParams);
    }
    let string = |key: &str| p[key].as_str().ok_or(Fault::InvalidParams);
    let action = match method {
        "protocol_info" => {
            return Ok(Reply::Ready(json!({
                "protocol_version": PROTOCOL_VERSION,
                "host": host.host_kind(),
                "transports": ["stdio", "loopback"],
                "delivery_phases": host.delivery_phases(),
                "methods": METHODS,
            })));
        }
        "query_semantic_tree" => {
            let tree = host.tree()?;
            let nodes: Vec<_> = tree
                .iter()
                .map(|node| {
                    json!({
                        "generation": node.id.get(),
                        "key": host.key(node.id),
                        "role": role_name(node.role),
                        "name": node.label,
                        "value": node.value,
                        "bounds": bounds(node.rect),
                        "disabled": node.disabled,
                        "focused": node.focused,
                        "focusable": node.focusable,
                        "editable": node.editable,
                        "clickable": node.clickable,
                        "selected": node.selected,
                        "checked": node.checked,
                        "expanded": node.expanded,
                        "children": node.children.iter().map(|n|n.id.get()).collect::<Vec<_>>(),
                    })
                })
                .collect();
            return Ok(Reply::Ready(
                json!({"protocol_version": PROTOCOL_VERSION, "nodes": nodes, "focus": tree.focus.get()}),
            ));
        }
        "assert_frame_report" => {
            let expected = p
                .get("expected")
                .unwrap_or(p)
                .as_object()
                .filter(|m| !m.is_empty())
                .ok_or(Fault::InvalidParams)?;
            let actual = report(host.report()?);
            for (key, value) in expected {
                if actual.get(key).ok_or(Fault::InvalidParams)? != value {
                    return Err(Fault::AssertionFailed);
                }
            }
            return Ok(Reply::Ready(actual));
        }
        "key_chord" => {
            SemanticAction::KeyChord(string("chord")?.parse().map_err(|_| Fault::InvalidParams)?)
        }
        "screenshot_png" => return Ok(Reply::Screenshot),
        "find" | "click" | "type_ime" | "scroll" | "assert_text" => {
            let target = locator(p)?;
            let resolved = host.resolve(&target);
            let node = if let Some(generation) = p.get("generation") {
                let generation = generation.as_u64().ok_or(Fault::InvalidParams)?;
                match resolved {
                    Ok(n) if n.generation == generation => n,
                    Ok(_) | Err(Fault::NotFound) => return Err(Fault::StaleNode),
                    Err(e) => return Err(e),
                }
            } else {
                resolved?
            };
            match method {
                "find" => return Ok(Reply::Ready(node_value(&node))),
                "assert_text" => {
                    if node.value.as_deref().or(node.name.as_deref()) != Some(string("expected")?) {
                        return Err(Fault::AssertionFailed);
                    }
                    return Ok(Reply::Ready(json!(true)));
                }
                "click" => SemanticAction::Click(target),
                "scroll" => SemanticAction::Scroll {
                    target,
                    delta: delta(p)?,
                },
                _ => SemanticAction::TypeIme {
                    target,
                    text: string("text")?.to_owned(),
                },
            }
        }
        _ => return Err(Fault::MethodNotFound),
    };
    let receipt = host.drive(action)?;
    if receipt.needs_frame {
        Ok(Reply::AfterFrame(receipt.generation))
    } else {
        Ok(Reply::Ready(action_receipt(
            receipt.generation,
            "dispatched",
        )))
    }
}
