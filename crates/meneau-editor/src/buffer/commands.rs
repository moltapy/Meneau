//! One prefix edit per selected logical line, committed as a single change.
use super::*;

/// Line-based commands. An endpoint at the start of the following row excludes that row.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum LineEdit<'a> {
    /// Prefix every selected row with this many spaces.
    Indent(u8),
    /// Remove one leading tab or up to this many spaces.
    Outdent(u8),
    /// Add or remove a line comment after indentation on nonempty rows.
    ToggleComment(&'a str),
}
impl TextBuffer {
    /// Apply an undoable block command and preserve the directional selection.
    /// Refuse invalid prefixes, pending composition and edits that cannot fit
    /// the configured document or undo budget. No partial changes are committed.
    pub fn edit_lines(&mut self, command: LineEdit<'_>) -> bool {
        if !self.preedit.is_empty()
            || matches!(command, LineEdit::Indent(0) | LineEdit::Outdent(0))
            || matches!(command,LineEdit::ToggleComment(p) if p.is_empty() || p.contains(['\n','\r']) || p.starts_with(char::is_whitespace))
        {
            return false;
        }
        let selected = self.selection.range();
        let first = self.starts.row(selected.start.0);
        let last = self.starts.row(if selected.is_empty() {
            selected.end.0
        } else {
            selected.end.0 - 1
        });
        let start = self.starts.get(first).unwrap_or_default();
        let end = self.starts.get(last + 1).unwrap_or(self.text.len());
        let source = &self.text[start..end];
        if source.len() > self.history_budget {
            return false;
        }
        let max = self
            .limit
            .saturating_sub(self.text.len() - (end - start))
            .min(self.history_budget.saturating_sub(end - start));
        let uncomment = if let LineEdit::ToggleComment(p) = command {
            source
                .split_inclusive('\n')
                .map(|s| s.trim_start_matches([' ', '\t']))
                .all(|s| s.trim().is_empty() || s.starts_with(p))
        } else {
            false
        };
        let mut output = String::with_capacity(source.len().min(max));
        let mut after = self.selection;
        let mut old = start;
        for line in source
            .split_inclusive('\n')
            .chain((source.is_empty()).then_some(""))
        {
            let content = line.trim_start_matches([' ', '\t']);
            let indent = line.len() - content.len();
            let (pos, remove, insert) = match command {
                LineEdit::Indent(n) => (0, 0, " ".repeat(n.into())),
                LineEdit::Outdent(n) => (
                    0,
                    if line.starts_with('\t') {
                        1
                    } else {
                        line.bytes()
                            .take(n.into())
                            .take_while(|b| *b == b' ')
                            .count()
                    },
                    String::new(),
                ),
                LineEdit::ToggleComment(_) if content.trim().is_empty() => (0, 0, String::new()),
                LineEdit::ToggleComment(p) if uncomment => (
                    indent,
                    p.len() + usize::from(content[p.len()..].starts_with(' ')),
                    String::new(),
                ),
                LineEdit::ToggleComment(p) => (indent, 0, format!("{p} ")),
            };
            if line.len() - remove + insert.len() > max.saturating_sub(output.len()) {
                return false;
            }
            let new = start + output.len();
            let map = |offset: RawByteOffset| {
                let col = offset.0 - old;
                RawByteOffset(
                    new + if col < pos {
                        col
                    } else {
                        pos + insert.len() + col.saturating_sub(pos + remove)
                    },
                )
            };
            if (old..=old + line.len()).contains(&self.selection.anchor.0) {
                after.anchor = map(self.selection.anchor);
            }
            if (old..=old + line.len()).contains(&self.selection.focus.0) {
                after.focus = map(self.selection.focus);
            }
            output.push_str(&line[..pos]);
            output.push_str(&insert);
            output.push_str(&line[pos + remove..]);
            old += line.len();
        }
        if source == output || !self.replace(RawByteOffset(start)..RawByteOffset(end), &output) {
            return false;
        }
        after.anchor = RawByteOffset(ceil_boundary(&self.text, after.anchor.0));
        after.focus = RawByteOffset(ceil_boundary(&self.text, after.focus.0));
        self.selection = after;
        if let Some(c) = self.undo.back_mut() {
            c.after = after;
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_selection_excludes_trailing_line_and_roundtrips_history() {
        let mut b = TextBuffer::new(DocumentId(3), "猫\r\n\tbeta\r\nlast".into());
        b.select_to(b.line_start(2).unwrap(), false);
        b.select_to(RawByteOffset(0), true);
        let sel = b.selection();
        assert!(b.edit_lines(LineEdit::Indent(2)));
        let indented = b.selection();
        assert_eq!(b.text(), "  猫\r\n  \tbeta\r\nlast");
        assert_eq!(indented.anchor, b.line_start(2).unwrap());
        assert_eq!(indented.focus, RawByteOffset(2));
        assert!(b.undo() && !b.is_modified());
        assert_eq!(b.selection(), sel);
        assert!(b.redo() && b.is_modified());
        assert_eq!(b.selection(), indented);
        assert!(b.edit_lines(LineEdit::Outdent(2)));
        assert_eq!(b.selection(), sel);
        b.mark_saved();
        assert!(b.edit_lines(LineEdit::ToggleComment("//")));
        assert_eq!(b.text(), "// 猫\r\n\t// beta\r\nlast");
        assert!(b.edit_lines(LineEdit::ToggleComment("//")));
        assert_eq!(b.text(), "猫\r\n\tbeta\r\nlast");
        assert!(b.undo() && b.undo() && !b.is_modified());
        assert!(b.undo() && b.is_modified());
        assert!(b.insert("branch") && b.is_modified() && !b.redo());
    }
    #[test]
    fn limits_composition_and_empty_final_row() {
        let mut b = TextBuffer::new(DocumentId(2), "a\n".into());
        b.navigate(Motion::Last, false);
        b.set_byte_limit(4);
        assert!(!b.edit_lines(LineEdit::Indent(3)));
        b.set_preedit("x");
        assert!(!b.edit_lines(LineEdit::Indent(2)));
        b.set_preedit("");
        assert!(b.edit_lines(LineEdit::Indent(2)));
        assert_eq!(b.text(), "a\n  ");
        b.set_history_budget(1);
        assert!(!b.edit_lines(LineEdit::Outdent(2)));
        assert_eq!(b.revision(), Revision(1));
    }
}
