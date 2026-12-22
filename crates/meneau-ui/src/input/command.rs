//! Command registration, metadata, and execution.
//!
//! A [`CommandRegistry`] owns application commands as stable [`CommandId`]
//! values plus metadata and an execution callback. It is deliberately
//! independent of [`Keymap`](crate::Keymap): a keymap resolves chords to
//! `CommandId`s, and the application passes the resolved identifier to
//! [`CommandRegistry::execute`]. The same registry can therefore serve a menu,
//! a command palette, toolbar buttons, and keyboard shortcuts without teaching
//! any of them how a command is implemented. [`CommandPaletteModel`] provides
//! the optional palette projection: it snapshots command metadata, filters it
//! by query, skips disabled rows during selection, and executes through this
//! registry.
//!
//! [`CommandPaletteModel`]: crate::CommandPaletteModel
//!
//! Commands are UI-thread values. Their callbacks take `&mut S`, where `S` is
//! the application state type, and do not receive a [`AppContext`]. The caller
//! executes a command and then marks the app dirty or invalidates the affected
//! painted state itself.
//!
//! ```
//! use meneau_core::{InputKey, Modifiers};
//! use meneau_ui::{
//!     Command, CommandId, CommandOutcome, CommandRegistry, KeyChord, KeyContextStack, Keymap,
//! };
//!
//! #[derive(Default)]
//! struct Editor {
//!     saves: u32,
//!     dirty: bool,
//! }
//!
//! let mut registry = CommandRegistry::new();
//! registry
//!     .register(
//!         Command::new("file.save", "Save file", |editor: &mut Editor| {
//!             editor.saves += 1;
//!             editor.dirty = false;
//!         })
//!         .with_category("File")
//!         .enabled_when(|editor| editor.dirty),
//!     )
//!     .unwrap();
//!
//! let save = CommandId::new("file.save");
//! let mut keymap = Keymap::new();
//! keymap.bind(
//!     KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL),
//!     save.clone(),
//! );
//!
//! let contexts = KeyContextStack::new();
//! let chord = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
//! let resolved = keymap.resolve(&contexts, chord).unwrap().clone();
//!
//! let mut editor = Editor {
//!     dirty: true,
//!     ..Editor::default()
//! };
//! assert_eq!(
//!     registry.execute(&mut editor, &resolved),
//!     CommandOutcome::Executed
//! );
//! assert_eq!(editor.saves, 1);
//! assert!(!editor.dirty);
//! ```
//!
//! [`AppContext`]: crate::runtime::AppContext

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;

type EnabledPredicate<S> = Box<dyn Fn(&S) -> bool>;
type CommandCallback<S> = Box<dyn Fn(&mut S)>;

/// A stable, application-defined command identifier.
///
/// Identifiers are compared exactly and are case-sensitive. They are not
/// trimmed: registration rejects an empty or whitespace-only identifier, but
/// otherwise the stored text is the command's identity. Use namespaced names
/// such as `"file.save"` or `"editor.toggle-wrap"` when commands come from
/// several modules.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandId(String);

impl CommandId {
    /// Creates an identifier from owned or borrowed text.
    ///
    /// This constructor performs no validation. [`CommandRegistry::register`]
    /// rejects an empty identifier.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for CommandId {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}

impl From<String> for CommandId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl AsRef<str> for CommandId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for CommandId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A registered command: metadata plus its execution callback.
///
/// Construct one with [`Command::new`], optionally add a category,
/// description, and enabled predicate, then register it with a
/// [`CommandRegistry`]. The callback is not invoked by this type directly;
/// [`CommandRegistry::execute`] checks the predicate first.
#[must_use]
pub struct Command<S> {
    id: CommandId,
    title: String,
    category: Option<String>,
    description: Option<String>,
    enabled: Option<EnabledPredicate<S>>,
    run: CommandCallback<S>,
}

impl<S> Command<S> {
    /// Creates a command with a required identifier, accessible title, and
    /// callback.
    ///
    /// The title should be human-readable and non-empty; registration rejects
    /// an empty or whitespace-only title. The callback runs only through
    /// [`CommandRegistry::execute`] and only while the command is enabled.
    pub fn new(
        id: impl Into<CommandId>,
        title: impl Into<String>,
        run: impl Fn(&mut S) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: None,
            description: None,
            enabled: None,
            run: Box::new(run),
        }
    }

    /// Sets the command's grouping label, such as `"File"` or `"Editor"`.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Sets a secondary description, such as a shortcut hint or a one-line
    /// explanation for a command palette.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Gates execution on `predicate` evaluating to `true`.
    ///
    /// The predicate receives the application state and is evaluated on every
    /// [`CommandRegistry::execute`] and [`CommandRegistry::enabled`] call. A
    /// disabled command remains registered and keeps its metadata; the
    /// callback is not invoked. Calling this method again replaces the
    /// previous predicate.
    pub fn enabled_when(mut self, predicate: impl Fn(&S) -> bool + 'static) -> Self {
        self.enabled = Some(Box::new(predicate));
        self
    }

    /// Returns the command identifier.
    pub fn id(&self) -> &CommandId {
        &self.id
    }

    /// Returns the accessible command title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the optional grouping label.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }

    /// Returns the optional secondary description.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Returns whether the command's predicate currently allows execution.
    pub fn is_enabled(&self, state: &S) -> bool {
        self.enabled
            .as_ref()
            .is_none_or(|predicate| predicate(state))
    }

    fn execute(&self, state: &mut S) {
        (self.run)(state);
    }
}

impl<S> fmt::Debug for Command<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Command")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("category", &self.category)
            .field("description", &self.description)
            .field("has_enabled_predicate", &self.enabled.is_some())
            .finish()
    }
}

/// The result of asking a [`CommandRegistry`] to execute a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandOutcome {
    /// The command was registered, enabled, and its callback ran.
    Executed,
    /// The command was registered but its predicate returned `false`.
    Disabled,
    /// No command with the requested identifier was registered.
    Unknown,
}

/// A stable-order registry of application commands.
///
/// Commands are stored in registration order, which is the order a command
/// palette, menu, or test should present them in. Identifiers must be unique;
/// registering a duplicate fails without replacing the existing command.
/// Removing a command preserves the relative order of the remaining
/// commands. The registry is not cloneable because command callbacks are
/// single-owner closures.
///
/// The registry does not assign shortcuts. Bind [`CommandId`] actions in a
/// [`Keymap`](crate::Keymap), which keeps key contexts, user overrides, and
/// conflict validation separate from command implementation.
pub struct CommandRegistry<S> {
    commands: Vec<Command<S>>,
    index: HashMap<CommandId, usize>,
}

impl<S> Default for CommandRegistry<S> {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<S> CommandRegistry<S> {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `command` at the end of the registry.
    ///
    /// Fails without changing the registry when the identifier is empty or
    /// whitespace-only, the title is empty or whitespace-only, or the
    /// identifier is already registered. On failure, ownership of `command`
    /// is dropped.
    pub fn register(&mut self, command: Command<S>) -> Result<(), CommandRegistryError> {
        if command.id.as_str().trim().is_empty() {
            return Err(CommandRegistryError::EmptyId);
        }
        if command.title.trim().is_empty() {
            return Err(CommandRegistryError::EmptyTitle {
                id: command.id.clone(),
            });
        }
        if self.index.contains_key(command.id.as_str()) {
            return Err(CommandRegistryError::DuplicateId { id: command.id });
        }
        let position = self.commands.len();
        self.index.insert(command.id.clone(), position);
        self.commands.push(command);
        Ok(())
    }

    /// Removes and returns the command with `id`.
    ///
    /// Remaining commands keep their relative order. Shortcuts are not
    /// touched; a keymap may still resolve to the removed identifier, in which
    /// case [`CommandRegistry::execute`] returns [`CommandOutcome::Unknown`].
    pub fn remove(&mut self, id: impl AsRef<str>) -> Option<Command<S>> {
        let position = self.index.remove(id.as_ref())?;
        let command = self.commands.remove(position);
        for (position, command) in self.commands.iter().enumerate() {
            self.index.insert(command.id.clone(), position);
        }
        Some(command)
    }

    /// Returns the command with `id`, if registered.
    pub fn get(&self, id: impl AsRef<str>) -> Option<&Command<S>> {
        self.index
            .get(id.as_ref())
            .map(|position| &self.commands[*position])
    }

    /// Returns whether a command with `id` is registered.
    pub fn contains(&self, id: impl AsRef<str>) -> bool {
        self.index.contains_key(id.as_ref())
    }

    /// Returns the registered commands in registration order.
    pub fn commands(&self) -> &[Command<S>] {
        &self.commands
    }

    /// Returns whether no commands are registered.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Returns the number of registered commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns the current enabled state of `id`.
    ///
    /// Returns `None` when the command is not registered. Command palettes and
    /// menus can use this to paint disabled rows without executing anything.
    pub fn enabled(&self, state: &S, id: impl AsRef<str>) -> Option<bool> {
        self.get(id).map(|command| command.is_enabled(state))
    }

    /// Executes the command with `id` against `state`.
    ///
    /// Returns [`CommandOutcome::Unknown`] for an unregistered identifier,
    /// [`CommandOutcome::Disabled`] when the command's predicate returns
    /// `false`, and [`CommandOutcome::Executed`] after the callback runs. The
    /// registry borrows state mutably for this call, so the callback cannot
    /// access the registry reentrantly. The caller should mark the app dirty
    /// after an executed command that changed painted state.
    pub fn execute(&self, state: &mut S, id: impl AsRef<str>) -> CommandOutcome {
        let Some(command) = self.get(id) else {
            return CommandOutcome::Unknown;
        };
        if !command.is_enabled(state) {
            return CommandOutcome::Disabled;
        }
        command.execute(state);
        CommandOutcome::Executed
    }
}

impl<S> fmt::Debug for CommandRegistry<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_list()
            .entries(self.commands.iter().map(Command::id))
            .finish()
    }
}

/// An error from registering a command.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommandRegistryError {
    /// The command identifier was empty or whitespace-only.
    #[error("command identifier must not be empty")]
    EmptyId,
    /// The command title was empty or whitespace-only.
    #[error("command `{id}` must have a non-empty title")]
    EmptyTitle {
        /// The rejected command identifier.
        id: CommandId,
    },
    /// Another command already uses the identifier.
    #[error("command `{id}` is already registered")]
    DuplicateId {
        /// The duplicate identifier.
        id: CommandId,
    },
}
