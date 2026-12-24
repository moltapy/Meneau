use crate::*;
use accesskit::{Action, ActionData, Role};
use std::num::NonZeroU64;

/// Transient input state, owned by a single kernel.
#[derive(Default)]
pub(crate) struct Interaction {
    pub hover: Option<NodeId>,
    pub focus: Option<NodeId>,
    pub capture: Option<NodeId>,
    pub ime: Option<MountId>,
    reset_ime: bool,
    pub modal_dirty: bool,
    modals: Vec<(NodeId, Option<NodeId>)>,
}

/// A validated delivery to the owning component.
#[derive(Debug, Clone)]
pub struct Delivery {
    /// Recipient of this event.
    pub target: NodeId,
    /// Validate again after asynchronous work.
    pub mount: MountId,
    /// Projection that supplied the binding. Mount identity alone survives reorders.
    pub projected_at: TransactionId,
    /// Binding in the component's local action table.
    pub action: Option<u64>,
}
impl Kernel {
    fn within(&self, mut id: NodeId, root: NodeId) -> bool {
        loop {
            if id == root {
                return true;
            }
            let Some(parent) = self.node(id).and_then(|n| n.parent) else {
                return false;
            };
            id = parent;
        }
    }
    fn modal(&self) -> Option<NodeId> {
        self.interaction.modals.last().map(|m| m.0)
    }
    /// Whether an attached node can receive input in the current focus scope.
    pub fn interactive(&self, mut id: NodeId) -> bool {
        let mut in_scope = self.modal().is_none();
        loop {
            if self.props(id).is_none_or(|p| p.disabled) {
                return false;
            }
            in_scope |= self.modal() == Some(id);
            let Some(parent) = self.node(id).and_then(|n| n.parent) else {
                return in_scope;
            };
            id = parent;
        }
    }
    pub(crate) fn deactivate(&mut self, root: NodeId) {
        if self.capture().is_some_and(|n| self.within(n, root)) {
            self.release_capture();
        }
        if self.interaction.hover.is_some_and(|n| self.within(n, root)) {
            self.hover(None);
        }
        if self.focus().is_some_and(|n| self.within(n, root)) {
            self.set_focus(None);
        }
    }
    pub(crate) fn sync_scope(&mut self) {
        if self.interaction.modals.is_empty() && !self.interaction.modal_dirty {
            return;
        }
        self.interaction.modal_dirty = false;
        let old = self.modal();
        let mut next = vec![];
        let mut stack: Vec<_> = self.root.into_iter().collect();
        while let Some(id) = stack.pop() {
            if self.props(id).expect("live child").modal {
                next.push(id);
            }
            stack.extend(
                self.node(id)
                    .expect("live child")
                    .children
                    .iter()
                    .rev()
                    .copied(),
            );
        }
        let mut restore = self.focus();
        let common = self
            .interaction
            .modals
            .iter()
            .zip(&next)
            .take_while(|(m, id)| m.0 == **id)
            .count();
        for (_, previous) in self.interaction.modals.drain(common..).rev() {
            restore = previous;
        }
        for id in next.into_iter().skip(common) {
            self.interaction.modals.push((id, restore));
            restore = Some(id);
        }
        if old != self.modal() {
            self.full_semantics = true;
            self.release_capture();
            self.hover(None);
            if self.interaction.ime.take().is_some() {
                self.interaction.reset_ime = true;
            }
            let target = restore
                .filter(|&id| self.interactive(id) && Some(id) != self.modal())
                .or_else(|| {
                    self.modal()
                        .and_then(|m| self.tab_order(m).first().copied().or(Some(m)))
                });
            self.set_focus(target);
        }
    }
    fn group(&self, id: NodeId) -> bool {
        matches!(
            self.props(id).and_then(|p| p.role),
            Some(
                Role::TabList
                    | Role::RadioGroup
                    | Role::Menu
                    | Role::ListBox
                    | Role::Tree
                    | Role::Grid
                    | Role::Row
                    | Role::Toolbar
            )
        )
    }
    fn group_items(&self, id: NodeId) -> Vec<NodeId> {
        self.node(id)
            .expect("live child")
            .children
            .iter()
            .copied()
            .filter(|c| {
                self.node(*c).expect("live child").kind == WidgetKind::Button
                    && !self.props(*c).expect("live child").disabled
            })
            .collect()
    }
    fn tab_order(&self, root: NodeId) -> Vec<NodeId> {
        let mut order = vec![];
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let n = self.node(id).expect("live child");
            if self.props(id).expect("live child").disabled {
                continue;
            }
            if self.group(id) {
                if self.props(id).and_then(|p| p.role) == Some(Role::Grid)
                    && let Some(&header) = n.children.first()
                    && matches!(
                        self.props(header).and_then(|p| p.collection),
                        Some(CollectionInfo::Row(0))
                    )
                    && self
                        .node(header)
                        .is_some_and(|n| n.kind == WidgetKind::Container)
                {
                    order.extend(self.tab_order(header));
                    if n.children.len() == 1 {
                        continue;
                    }
                }
                let items = self.group_items(id);
                if let Some(item) =
                    self.focus()
                        .filter(|i| items.contains(i))
                        .or_else(|| {
                            items.iter().copied().find(|i| {
                                self.props(*i).expect("live child").selected == Some(true)
                            })
                        })
                        .or_else(|| items.first().copied())
                {
                    order.push(item);
                    continue;
                }
            }
            if matches!(
                n.kind,
                WidgetKind::Button | WidgetKind::Slider | WidgetKind::Editor | WidgetKind::Viewport
            ) {
                order.push(id);
            }
            stack.extend(n.children.iter().rev().copied());
        }
        order
    }
    fn hit(&self, id: NodeId, p: Point) -> Option<NodeId> {
        let node = self.node(id)?;
        if !node.clip.contains(p.x, p.y) {
            return None;
        }
        node.children
            .iter()
            .rev()
            .find_map(|&c| self.hit(c, p))
            .or_else(|| self.inside(id, p).then_some(id))
    }
    /// Topmost logical hit, clipped and inverse transformed.
    pub fn hit_test(&self, p: Point) -> Option<NodeId> {
        self.hit(self.modal().or(self.root)?, p)
    }
    /// Active keyboard target.
    pub fn focus(&self) -> Option<NodeId> {
        self.interaction.focus
    }
    /// Captured pointer owner.
    pub fn capture(&self) -> Option<NodeId> {
        self.interaction.capture
    }
    /// Focus changes update paint and accessibility focus independently.
    pub fn set_focus(&mut self, target: Option<NodeId>) -> bool {
        if target.is_some_and(|id| !self.interactive(id)) {
            return false;
        }
        self.begin();
        let old = self.interaction.focus;
        if old != target {
            if self.interaction.ime.take().is_some() {
                self.interaction.reset_ime = true;
            }
            self.interaction.focus = target;
            for id in [old, target].into_iter().flatten() {
                self.mark(id, DirtyFlags::PAINT_PROP)
            }
        }
        true
    }
    // Labels and decorative descendants inherit their control. Keep hit_test
    // geometric so text selection and diagnostics can still resolve the leaf.
    fn pointer_owner(&self, mut id: NodeId) -> Option<NodeId> {
        loop {
            let node = self.node(id)?;
            let props = self.props(id)?;
            if props.disabled {
                return None;
            }
            if (!props.decorative
                && node.kind != WidgetKind::Text
                && props.role != Some(Role::Cell))
                || props.action.is_some()
            {
                return self.interactive(id).then_some(id);
            }
            id = node.parent?;
        }
    }
    /// Resolve hover from the geometric hit using the same owner as a press.
    pub fn hover(&mut self, target: Option<NodeId>) {
        self.begin();
        let target = target.and_then(|id| self.pointer_owner(id));
        let old = self.interaction.hover;
        if old != target {
            self.interaction.hover = target;
            for id in [old, target].into_iter().flatten() {
                self.mark(id, DirtyFlags::PAINT_PROP)
            }
        }
    }
    fn release_capture(&mut self) -> Option<NodeId> {
        let id = self.interaction.capture.take()?;
        if self
            .props(id)
            .is_some_and(|p| p.pressed.is_some() || p.hover.is_some())
        {
            self.mark(id, DirtyFlags::PAINT_PROP);
        }
        Some(id)
    }
    /// Begin a pointer gesture. Its owner survives moves outside the client area.
    pub fn press(&mut self, p: Point) -> Option<NodeId> {
        let id = self.pointer_owner(self.hit_test(p)?)?;
        if !self.set_focus(Some(id)) {
            return None;
        }
        self.release_capture();
        self.interaction.capture = Some(id);
        if self
            .props(id)
            .is_some_and(|p| p.pressed.is_some() || p.hover.is_some())
        {
            self.mark(id, DirtyFlags::PAINT_PROP);
        }
        Some(id)
    }
    fn delivery(&self, id: NodeId) -> Option<Delivery> {
        let n = self.node(id)?;
        let props = self.props(id)?;
        self.interactive(id).then_some(Delivery {
            target: id,
            mount: n.mount,
            projected_at: n.projected_at,
            action: props.action,
        })
    }
    /// Complete a gesture and activate only inside the original owner.
    pub fn release(&mut self, p: Point) -> Option<Delivery> {
        self.begin();
        let id = self.release_capture()?;
        if !self.inside(id, p) || self.props(id)?.modal {
            return None;
        }
        self.delivery(id)
    }
    /// Route normalized primary-pointer events.
    pub fn pointer(
        &mut self,
        event: &meneau_core::ui_events::pointer::PointerEvent,
    ) -> Option<Delivery> {
        use meneau_core::ui_events::pointer::PointerEvent::*;
        if !event.is_primary_pointer() {
            return None;
        }
        match event {
            Move(e) => {
                let p = e.current.logical_position();
                self.hover(self.hit_test(Point::new(p.x as f32, p.y as f32)));
            }
            Down(e) => {
                let p = e.state.logical_position();
                self.press(Point::new(p.x as f32, p.y as f32));
            }
            Up(e) => {
                let p = e.state.logical_position();
                return self.release(Point::new(p.x as f32, p.y as f32));
            }
            Cancel(_) => {
                self.release_capture();
                self.hover(None)
            }
            Leave(_) => self.hover(None),
            _ => {}
        }
        None
    }
    /// Route keyboard navigation and activation in current tree order.
    pub fn key(&mut self, key: &meneau_core::InputKey, shift: bool) -> Option<Delivery> {
        use meneau_core::InputKey;
        match key {
            InputKey::Tab => {
                let mut order = self.tab_order(self.modal().or(self.root)?);
                if order.is_empty() {
                    self.set_focus(self.modal());
                    return None;
                }
                if shift {
                    order.reverse()
                }
                let i = order
                    .iter()
                    .position(|&id| Some(id) == self.focus())
                    .map_or(0, |i| i + 1);
                self.set_focus(order.get(i).or(order.first()).copied());
            }
            InputKey::ArrowUp
            | InputKey::ArrowDown
            | InputKey::ArrowLeft
            | InputKey::ArrowRight
            | InputKey::Home
            | InputKey::End => {
                let id = self.focus()?;
                let parent = self.node(id)?.parent?;
                if !self.group(parent) {
                    return None;
                }
                let items = self.group_items(parent);
                let i = items.iter().position(|x| *x == id)?;
                if matches!(key, InputKey::ArrowLeft | InputKey::ArrowRight)
                    && let Some(CollectionInfo::Depth(depth)) = self.props(id)?.collection
                {
                    let right = matches!(key, InputKey::ArrowRight);
                    if self.props(id)?.expanded == Some(!right) {
                        return self.delivery(id);
                    }
                    let level = |id: NodeId| match self.props(id)?.collection? {
                        CollectionInfo::Depth(level) => Some(level),
                        _ => None,
                    };
                    let next = if right {
                        items
                            .get(i + 1)
                            .copied()
                            .filter(|&c| level(c).is_some_and(|l| l > depth))
                    } else {
                        items[..i]
                            .iter()
                            .rev()
                            .copied()
                            .find(|&c| level(c).is_some_and(|l| l < depth))
                    };
                    if let Some(next) = next {
                        self.set_focus(Some(next));
                    }
                    return None;
                }
                let next = match key {
                    InputKey::Home => 0,
                    InputKey::End => items.len() - 1,
                    InputKey::ArrowLeft | InputKey::ArrowUp => (i + items.len() - 1) % items.len(),
                    _ => (i + 1) % items.len(),
                };
                let target = items[next];
                if self.set_focus(Some(target))
                    && target != id
                    && matches!(
                        self.props(parent)?.role,
                        Some(Role::TabList | Role::RadioGroup)
                    )
                {
                    return self.delivery(target);
                }
            }
            InputKey::Escape => {
                self.begin();
                self.release_capture();
                if self.interaction.ime.take().is_some() {
                    self.interaction.reset_ime = true;
                } else if let Some(id) = self.modal()
                    && self.props(id)?.action.is_some()
                {
                    return self.delivery(id);
                }
            }
            InputKey::Enter | InputKey::Space => {
                self.begin();
                let id = self.focus()?;
                if self.node(id)?.kind == WidgetKind::Button {
                    return self.delivery(id);
                }
            }
            _ => {}
        }
        None
    }
    /// Cancel platform-bound ownership on native focus loss.
    pub fn blur(&mut self) {
        self.release_capture();
        self.hover(None);
        self.set_focus(None);
    }
    /// Start an input composition only on the focused lifetime.
    pub fn begin_ime(&mut self, m: MountId) -> bool {
        if self.deliver(m).is_some_and(|id| Some(id) == self.focus()) {
            self.interaction.ime = Some(m);
            true
        } else {
            false
        }
    }
    /// Consume an IME session at most once.
    pub fn finish_ime(&mut self, m: MountId) -> bool {
        self.begin();
        if self.interaction.ime == Some(m) {
            self.interaction.ime = None;
            true
        } else {
            self.stats.rejected.push(m);
            false
        }
    }
    /// Cancel a live composition and ask the host to clear native preedit.
    pub fn cancel_ime(&mut self, m: MountId) {
        if self.finish_ime(m) {
            self.interaction.reset_ime = true;
        }
    }
    /// Consume a pending native reset after application synchronization.
    pub fn take_ime_reset(&mut self) -> bool {
        std::mem::take(&mut self.interaction.reset_ime)
    }
    /// Coalesce repeated viewport requests into one paint slot.
    pub fn mark_viewport_dirty(&mut self, id: NodeId) -> bool {
        let Some(n) = self.node(id) else { return false };
        if n.kind != WidgetKind::Viewport {
            return false;
        }
        if !n.dirty.contains(DirtyFlags::VIEWPORT_FRAME) {
            self.begin();
            self.mark(id, DirtyFlags::VIEWPORT_FRAME)
        }
        true
    }
    pub(crate) fn accessible(&self, id: NodeId) -> (accesskit::NodeId, accesskit::Node) {
        let n = self.node(id).expect("live node");
        let p = self.props(id).expect("live properties");
        let role = p.role.unwrap_or(match n.kind {
            WidgetKind::Button => Role::Button,
            WidgetKind::Slider => Role::Slider,
            WidgetKind::Text if p.run.is_some() => Role::TextRun,
            WidgetKind::Text => Role::Label,
            WidgetKind::Editor => Role::MultilineTextInput,
            WidgetKind::Scroll => Role::ScrollView,
            _ => Role::GenericContainer,
        });
        let mut out = accesskit::Node::new(role);
        match p.collection {
            Some(CollectionInfo::Grid { rows, columns }) => {
                out.set_row_count(rows);
                out.set_column_count(columns);
            }
            Some(CollectionInfo::Row(row)) => out.set_row_index(row),
            Some(CollectionInfo::Cell(col)) => out.set_column_index(col),
            Some(CollectionInfo::Header(col, dir)) => {
                out.set_column_index(col);
                if let Some(d) = dir {
                    out.set_sort_direction(d);
                }
            }
            Some(CollectionInfo::Depth(depth)) => out.set_level(usize::from(depth) + 1),
            None => {}
        }
        if p.modal {
            out.set_modal();
        }
        if let Some(expanded) = p.expanded {
            out.set_expanded(expanded);
        }
        if let Some(f) = p.progress {
            out.set_min_numeric_value(0.);
            out.set_max_numeric_value(1.);
            out.set_numeric_value(f.into());
        }
        let r = n.bounds.intersect(n.clip);
        out.set_bounds(accesskit::Rect::new(
            r.x as f64,
            r.y as f64,
            r.right() as f64,
            r.bottom() as f64,
        ));
        out.set_children(
            n.children
                .iter()
                .filter_map(|c| self.node(*c))
                .map(|c| accesskit::NodeId::from(c.semantic.0.get()))
                .collect::<Vec<_>>(),
        );
        if let Some(s) = n.selection {
            out.set_text_selection(s)
        }
        if let Some(m) = &p.run {
            out.set_value(p.text.to_string());
            out.set_character_lengths(m.lengths.clone());
            out.set_character_positions(m.positions.clone());
            out.set_character_widths(m.widths.clone());
        } else if !p.text.is_empty() {
            out.set_label(p.text.to_string())
        }
        if p.decorative
            || self
                .modal()
                .is_some_and(|m| !self.within(id, m) && !self.within(m, id))
        {
            out.set_hidden();
        }
        if let Some(name) = &p.name {
            out.set_label(name.to_string());
        }
        if let Some(selected) = p.selected {
            if matches!(
                role,
                Role::Tab | Role::ListBoxOption | Role::TreeItem | Role::Row
            ) {
                out.set_selected(selected);
            } else {
                out.set_toggled(if selected {
                    accesskit::Toggled::True
                } else {
                    accesskit::Toggled::False
                });
            }
        }
        if let Some(slider) = p.slider {
            out.set_numeric_value(slider.fraction as f64);
            out.set_min_numeric_value(0.);
            out.set_max_numeric_value(1.);
            if !p.disabled {
                for a in [Action::SetValue, Action::Increment, Action::Decrement] {
                    out.add_action(a)
                }
            }
        }
        if !self.interactive(id) {
            out.set_disabled()
        } else {
            if matches!(
                n.kind,
                WidgetKind::Button | WidgetKind::Slider | WidgetKind::Editor | WidgetKind::Viewport
            ) {
                out.add_action(Action::Focus);
                out.add_action(Action::Blur)
            }
            if role == Role::Splitter {
                out.add_action(Action::Increment);
                out.add_action(Action::Decrement);
            }
            if p.action.is_some() && !p.modal {
                out.add_action(Action::Click)
            }
            if n.kind == WidgetKind::Editor {
                for a in [
                    Action::SetValue,
                    Action::ReplaceSelectedText,
                    Action::SetTextSelection,
                    Action::ScrollUp,
                    Action::ScrollDown,
                ] {
                    out.add_action(a)
                }
            }
            if n.kind == WidgetKind::Scroll {
                out.set_scroll_y(n.scroll);
                for a in [
                    Action::ScrollUp,
                    Action::ScrollDown,
                    Action::SetScrollOffset,
                ] {
                    out.add_action(a)
                }
            }
        }
        (accesskit::NodeId::from(n.semantic.0.get()), out)
    }
    /// Resolve stable targets and validate payloads before routing the original action.
    /// Text positions remain run-relative character indices until the editor maps them.
    pub fn accessibility_action(&mut self, r: &accesskit::ActionRequest) -> Option<Delivery> {
        if r.target_tree != accesskit::TreeId::ROOT {
            return None;
        }
        let id = self.resolve(SemanticId(NonZeroU64::new(r.target_node.0)?))?;
        let delivery = self.delivery(id)?;
        if self.props(id)?.modal && r.action == Action::Click {
            return None;
        }
        match (&r.action, &r.data) {
            (Action::Focus, _) => {
                self.set_focus(Some(id));
            }
            (Action::Blur, _) if self.focus() == Some(id) => {
                self.set_focus(None);
            }
            (Action::SetScrollOffset, Some(ActionData::SetScrollOffset(p)))
                if p.x.is_finite() && p.y.is_finite() =>
            {
                if !self.apply_scroll_delta(id, p.y - self.node(id)?.scroll) {
                    return None;
                }
            }
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(_)))
            | (Action::SetValue | Action::ReplaceSelectedText, Some(ActionData::Value(_)))
                if self.node(id)?.kind == WidgetKind::Editor =>
            {
                self.begin();
            }
            (Action::SetValue, Some(ActionData::NumericValue(v))) if v.is_finite() => {
                self.begin();
            }
            (
                Action::Click
                | Action::Increment
                | Action::Decrement
                | Action::ScrollUp
                | Action::ScrollDown
                | Action::ScrollLeft
                | Action::ScrollRight,
                _,
            ) => {
                self.begin();
            }
            _ => return None,
        }
        Some(delivery)
    }
}

impl Kernel {
    /// Read-only semantic serialization for snapshots. Traversal order replaces
    /// process-specific identities so a new instance produces the same result.
    pub fn semantic_snapshot(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let mut stack = Vec::new();
        if let Some(root) = self.root() {
            stack.push((root, 0))
        }
        while let Some((id, depth)) = stack.pop() {
            let (_, node) = self.accessible(id);
            let _ = writeln!(
                out,
                "{depth} {:?} {:?} {:?} {:?} focus={} disabled={} scroll={:?}",
                node.role(),
                node.label(),
                node.value(),
                node.bounds(),
                self.focus() == Some(id),
                node.is_disabled(),
                node.scroll_y()
            );
            if let Some(n) = self.node(id) {
                stack.extend(n.children.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        out
    }
}
