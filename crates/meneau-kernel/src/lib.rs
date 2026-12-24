//! Retained UI execution shared by desktop, diagnostic and headless hosts.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod constraints;
mod description;
mod frame;
mod input;
mod paint;
mod tree;
pub use accesskit;
pub use constraints::*;
pub use description::*;
pub use frame::*;
pub use input::*;
pub use meneau_core::{self as core, Color, Point, Rect, Size, identity::*};
pub use taffy;
pub use tree::*;
