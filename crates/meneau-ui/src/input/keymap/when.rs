//! Keybinding condition sets and boolean `when` expression parsing/evaluation.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

#[cfg(doc)]
use super::{KeyContextStack, Keymap};

/// The set of named conditions currently true for keybinding evaluation.
///
/// Conditions are independent of [`KeyContextStack`]: contexts select a
/// precedence layer, while conditions gate individual bindings within a
/// layer. The application owns this set, updates it as state changes, and
/// passes it to [`Keymap::resolve_with_conditions`] or
/// [`Keymap::resolve_sequence_with_conditions`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyConditions {
    active: BTreeSet<String>,
}

impl KeyConditions {
    /// Creates a condition set from `conditions`.
    pub fn new<I, S>(conditions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            active: conditions.into_iter().map(Into::into).collect(),
        }
    }

    /// Marks `condition` as active, returning whether it was newly inserted.
    pub fn insert(&mut self, condition: impl Into<String>) -> bool {
        self.active.insert(condition.into())
    }

    /// Marks `condition` as inactive, returning whether it was present.
    pub fn remove(&mut self, condition: &str) -> bool {
        self.active.remove(condition)
    }

    /// Returns `true` when `condition` is active.
    pub fn contains(&self, condition: &str) -> bool {
        self.active.contains(condition)
    }

    /// Removes all active conditions.
    pub fn clear(&mut self) {
        self.active.clear();
    }

    /// Returns the number of active conditions.
    pub fn len(&self) -> usize {
        self.active.len()
    }

    /// Returns `true` when no condition is active.
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

impl<S: Into<String>> FromIterator<S> for KeyConditions {
    fn from_iter<I: IntoIterator<Item = S>>(conditions: I) -> Self {
        Self::new(conditions)
    }
}

/// A boolean expression over named keybinding conditions.
///
/// Supported syntax:
///
/// - condition names such as `editorFocus` (letters, digits, `_`, `-`, `.`)
/// - `!` for negation
/// - `&&` for conjunction
/// - `||` for disjunction
/// - parentheses
/// - the literals `true` and `false`
///
/// Precedence is `!`, then `&&`, then `||`. Use [`WhenExpr::parse`] for a
/// textual expression or the constructor methods for a programmatic one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct WhenExpr {
    root: WhenNode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WhenNode {
    Literal(bool),
    Condition(String),
    Not(Box<WhenNode>),
    And(Box<WhenNode>, Box<WhenNode>),
    Or(Box<WhenNode>, Box<WhenNode>),
}

impl WhenExpr {
    /// Creates an expression that references one named condition.
    ///
    /// Prefer condition names that [`WhenExpr::parse`] accepts so the
    /// expression can round-trip through text.
    pub fn condition(name: impl Into<String>) -> Self {
        Self {
            root: WhenNode::Condition(name.into()),
        }
    }

    /// Creates a constant expression.
    pub const fn literal(value: bool) -> Self {
        Self {
            root: WhenNode::Literal(value),
        }
    }

    /// Negates `self`.
    pub fn negate(self) -> Self {
        Self {
            root: WhenNode::Not(Box::new(self.root)),
        }
    }

    /// Combines `self` and `other` with `&&`.
    pub fn and(self, other: Self) -> Self {
        Self {
            root: WhenNode::And(Box::new(self.root), Box::new(other.root)),
        }
    }

    /// Combines `self` and `other` with `||`.
    pub fn or(self, other: Self) -> Self {
        Self {
            root: WhenNode::Or(Box::new(self.root), Box::new(other.root)),
        }
    }

    /// Parses a textual expression.
    pub fn parse(source: &str) -> Result<Self, WhenExprParseError> {
        WhenParser::new(source).parse()
    }

    /// Evaluates the expression against the active conditions.
    pub fn evaluate(&self, conditions: &KeyConditions) -> bool {
        self.root.evaluate(conditions)
    }

    /// Returns `true` when the expression refers to a named condition.
    ///
    /// A resolver without a condition set can only decide expressions that
    /// do not refer to one.
    pub fn references_condition(&self) -> bool {
        self.root.references_condition()
    }
}

impl WhenNode {
    fn evaluate(&self, conditions: &KeyConditions) -> bool {
        match self {
            Self::Literal(value) => *value,
            Self::Condition(name) => conditions.contains(name),
            Self::Not(inner) => !inner.evaluate(conditions),
            Self::And(left, right) => left.evaluate(conditions) && right.evaluate(conditions),
            Self::Or(left, right) => left.evaluate(conditions) || right.evaluate(conditions),
        }
    }

    fn references_condition(&self) -> bool {
        match self {
            Self::Literal(_) => false,
            Self::Condition(_) => true,
            Self::Not(inner) => inner.references_condition(),
            Self::And(left, right) => left.references_condition() || right.references_condition(),
            Self::Or(left, right) => left.references_condition() || right.references_condition(),
        }
    }

    fn precedence(&self) -> u8 {
        match self {
            Self::Or(..) => 1,
            Self::And(..) => 2,
            Self::Not(..) => 3,
            Self::Literal(..) | Self::Condition(..) => 4,
        }
    }

    fn fmt_with_precedence(&self, formatter: &mut fmt::Formatter<'_>, parent: u8) -> fmt::Result {
        let precedence = self.precedence();
        let parenthesize = precedence < parent;
        if parenthesize {
            formatter.write_str("(")?;
        }
        match self {
            Self::Literal(true) => formatter.write_str("true")?,
            Self::Literal(false) => formatter.write_str("false")?,
            Self::Condition(name) => formatter.write_str(name)?,
            Self::Not(inner) => {
                formatter.write_str("!")?;
                inner.fmt_with_precedence(formatter, precedence)?;
            }
            Self::And(left, right) => {
                left.fmt_with_precedence(formatter, precedence)?;
                formatter.write_str(" && ")?;
                // The parser is left-associative, so a same-precedence right
                // child needs parentheses to preserve the tree shape.
                right.fmt_with_precedence(formatter, precedence + 1)?;
            }
            Self::Or(left, right) => {
                left.fmt_with_precedence(formatter, precedence)?;
                formatter.write_str(" || ")?;
                right.fmt_with_precedence(formatter, precedence + 1)?;
            }
        }
        if parenthesize {
            formatter.write_str(")")?;
        }
        Ok(())
    }
}

impl std::ops::Not for WhenExpr {
    type Output = Self;

    fn not(self) -> Self::Output {
        self.negate()
    }
}

impl fmt::Display for WhenExpr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.root.fmt_with_precedence(formatter, 0)
    }
}

impl FromStr for WhenExpr {
    type Err = WhenExprParseError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        Self::parse(source)
    }
}

/// An error from parsing a [`WhenExpr`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid when expression at byte {position}: {message}")]
pub struct WhenExprParseError {
    message: String,
    position: usize,
}

impl WhenExprParseError {
    /// The parser's description of the problem.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The byte offset where parsing failed.
    pub fn position(&self) -> usize {
        self.position
    }
}

struct WhenParser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    position: usize,
}

impl<'a> WhenParser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            position: 0,
        }
    }

    fn parse(mut self) -> Result<WhenExpr, WhenExprParseError> {
        self.skip_whitespace();
        if self.at_end() {
            return Err(self.error("expected a condition"));
        }
        let root = self.parse_or()?;
        self.skip_whitespace();
        if !self.at_end() {
            let character = self.peek_char().unwrap_or('\0');
            return Err(self.error(format!("unexpected character `{character}`")));
        }
        Ok(WhenExpr { root })
    }

    fn parse_or(&mut self) -> Result<WhenNode, WhenExprParseError> {
        let mut node = self.parse_and()?;
        loop {
            self.skip_whitespace();
            if !self.consume("||") {
                break;
            }
            let right = self.parse_and()?;
            node = WhenNode::Or(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> Result<WhenNode, WhenExprParseError> {
        let mut node = self.parse_unary()?;
        loop {
            self.skip_whitespace();
            if !self.consume("&&") {
                break;
            }
            let right = self.parse_unary()?;
            node = WhenNode::And(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_unary(&mut self) -> Result<WhenNode, WhenExprParseError> {
        self.skip_whitespace();
        if self.consume("!") {
            return Ok(WhenNode::Not(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<WhenNode, WhenExprParseError> {
        self.skip_whitespace();
        if self.consume("(") {
            let node = self.parse_or()?;
            self.skip_whitespace();
            if !self.consume(")") {
                return Err(self.error("expected `)`"));
            }
            return Ok(node);
        }
        if let Some(name) = self.parse_identifier() {
            if name == "true" {
                return Ok(WhenNode::Literal(true));
            }
            if name == "false" {
                return Ok(WhenNode::Literal(false));
            }
            if matches!(name, "and" | "or" | "not") {
                return Err(self.error(format!("unexpected keyword `{name}`")));
            }
            let first = name.as_bytes()[0];
            if !(first.is_ascii_alphabetic() || first == b'_') {
                return Err(self.error("condition names must start with a letter or `_`"));
            }
            return Ok(WhenNode::Condition(name.to_owned()));
        }
        match self.peek_char() {
            Some(character) => {
                Err(self.error(format!("expected a condition or `(` before `{character}`")))
            }
            None => Err(self.error("expected a condition")),
        }
    }

    fn parse_identifier(&mut self) -> Option<&'a str> {
        let start = self.position;
        while let Some(&byte) = self.bytes.get(self.position) {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.') {
                self.position += 1;
            } else {
                break;
            }
        }
        (self.position > start).then(|| &self.source[start..self.position])
    }

    fn skip_whitespace(&mut self) {
        while let Some(&byte) = self.bytes.get(self.position) {
            if byte.is_ascii_whitespace() {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    fn consume(&mut self, text: &str) -> bool {
        if self.source[self.position..].starts_with(text) {
            self.position += text.len();
            true
        } else {
            false
        }
    }

    fn at_end(&self) -> bool {
        self.position >= self.bytes.len()
    }

    fn peek_char(&self) -> Option<char> {
        self.source[self.position..].chars().next()
    }

    fn error(&self, message: impl Into<String>) -> WhenExprParseError {
        WhenExprParseError {
            message: message.into(),
            position: self.position,
        }
    }
}
