//! Conservative diffs for text and line lists.
//!
//! These helpers find the common grapheme or line prefix and suffix. One
//! replacement range can cover several separated edits; that is intentional.
//! A larger range is safe for invalidation and reshaping, while a smaller
//! range based on a heuristic diff could miss a changed cluster.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// A contiguous replacement between two strings.
///
/// `old` and `new` are byte ranges into the inputs. They are always on
/// grapheme boundaries, so a caller can invalidate whole grapheme clusters
/// without splitting a combining sequence. The ranges describe one contiguous
/// change; multiple separated edits are covered by one larger range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChange {
    /// Changed bytes in the old string.
    pub old: Range<usize>,
    /// Changed bytes in the new string.
    pub new: Range<usize>,
}

impl TextChange {
    /// Finds the common grapheme prefix and suffix of `old` and `new`.
    pub fn between(old: &str, new: &str) -> Self {
        let mut prefix = 0;
        for ((old_start, old_grapheme), (_, new_grapheme)) in
            old.grapheme_indices(true).zip(new.grapheme_indices(true))
        {
            if old_grapheme != new_grapheme {
                break;
            }
            prefix = old_start + old_grapheme.len();
        }

        let mut suffix = 0;
        for ((old_start, old_grapheme), (new_start, new_grapheme)) in old
            .grapheme_indices(true)
            .rev()
            .zip(new.grapheme_indices(true).rev())
        {
            if old_grapheme != new_grapheme || old_start < prefix || new_start < prefix {
                break;
            }
            suffix += old_grapheme.len();
        }

        Self {
            old: prefix..old.len() - suffix,
            new: prefix..new.len() - suffix,
        }
    }

    /// Returns whether the two strings are identical.
    pub fn is_empty(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }

    /// Returns whether the change inserts text without deleting any.
    pub fn is_insertion(&self) -> bool {
        self.old.is_empty() && !self.new.is_empty()
    }

    /// Returns whether the change deletes text without inserting any.
    pub fn is_deletion(&self) -> bool {
        !self.old.is_empty() && self.new.is_empty()
    }
}

/// A contiguous replacement between two ordered line lists.
///
/// The ranges are line indices, not byte offsets. Identical leading and
/// trailing lines are excluded; a separated edit is covered by one larger
/// range. This is suitable for deciding which cached lines to invalidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineChange {
    /// Changed line indices in the old list.
    pub old: Range<usize>,
    /// Changed line indices in the new list.
    pub new: Range<usize>,
}

impl LineChange {
    /// Finds the common prefix and suffix of two ordered line lists.
    pub fn between<T: PartialEq>(old: &[T], new: &[T]) -> Self {
        let shared = old.len().min(new.len());
        let mut prefix = 0;
        while prefix < shared && old[prefix] == new[prefix] {
            prefix += 1;
        }

        let mut suffix = 0;
        while suffix < shared - prefix && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
        {
            suffix += 1;
        }

        Self {
            old: prefix..old.len() - suffix,
            new: prefix..new.len() - suffix,
        }
    }

    /// Returns whether the two lists are identical.
    pub fn is_empty(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_strings_have_an_empty_change() {
        let change = TextChange::between("hello", "hello");
        assert_eq!(change.old, 5..5);
        assert_eq!(change.new, 5..5);
        assert!(change.is_empty());
        assert!(!change.is_insertion());
        assert!(!change.is_deletion());
    }

    #[test]
    fn insertion_and_deletion_report_the_expected_side() {
        let insertion = TextChange::between("abcd", "abXYZcd");
        assert_eq!(insertion.old, 2..2);
        assert_eq!(insertion.new, 2..5);
        assert!(insertion.is_insertion());
        assert!(!insertion.is_deletion());

        let deletion = TextChange::between("abXYZcd", "abcd");
        assert_eq!(deletion.old, 2..5);
        assert_eq!(deletion.new, 2..2);
        assert!(deletion.is_deletion());
        assert!(!deletion.is_insertion());
    }

    #[test]
    fn replacement_keeps_the_common_prefix_and_suffix() {
        let change = TextChange::between("prefix old suffix", "prefix new suffix");
        assert_eq!(&"prefix old suffix"[change.old.clone()], "old");
        assert_eq!(&"prefix new suffix"[change.new.clone()], "new");
    }

    #[test]
    fn multiple_separated_edits_are_covered_by_one_range() {
        let old = "a one b two c";
        let new = "a ONE b TWO c";
        let change = TextChange::between(old, new);
        assert_eq!(&old[change.old.clone()], "one b two");
        assert_eq!(&new[change.new.clone()], "ONE b TWO");
    }

    #[test]
    fn unicode_clusters_stay_whole() {
        let old = "a😀b";
        let new = "a😃b";
        let change = TextChange::between(old, new);
        assert_eq!(&old[change.old.clone()], "😀");
        assert_eq!(&new[change.new.clone()], "😃");
        assert!(old.is_char_boundary(change.old.start));
        assert!(old.is_char_boundary(change.old.end));
        assert!(new.is_char_boundary(change.new.start));
        assert!(new.is_char_boundary(change.new.end));
    }

    #[test]
    fn combining_sequences_are_not_split() {
        let old = "e\u{301}x";
        let new = "ex";
        let change = TextChange::between(old, new);
        // The first grapheme differs, so the conservative range starts at zero.
        assert_eq!(change.old.start, 0);
        assert_eq!(change.new.start, 0);
        assert!(change.old.end >= "e\u{301}".len());
    }

    #[test]
    fn line_lists_report_a_contiguous_changed_range() {
        let old = ["a", "b", "c", "d"];
        let new = ["a", "x", "y", "d"];
        let change = LineChange::between(&old, &new);
        assert_eq!(change.old, 1..3);
        assert_eq!(change.new, 1..3);
        assert!(!change.is_empty());
    }

    #[test]
    fn line_insertions_and_identical_lists_are_handled() {
        let old = ["a", "b", "c"];
        let new = ["a", "x", "b", "c"];
        let change = LineChange::between(&old, &new);
        assert_eq!(change.old, 1..1);
        assert_eq!(change.new, 1..2);

        let same = LineChange::between(&old, &old);
        assert_eq!(same.old, 3..3);
        assert_eq!(same.new, 3..3);
        assert!(same.is_empty());
    }

    #[test]
    fn empty_inputs_are_supported() {
        let change = TextChange::between("", "");
        assert!(change.is_empty());
        assert_eq!(change.old, 0..0);
        assert_eq!(change.new, 0..0);

        let insertion = TextChange::between("", "abc");
        assert_eq!(insertion.old, 0..0);
        assert_eq!(insertion.new, 0..3);

        let lines = LineChange::between::<&str>(&[], &[]);
        assert!(lines.is_empty());
        assert_eq!(lines.old, 0..0);
        assert_eq!(lines.new, 0..0);
    }
}
