//! The window error types follow the same strategy.
//!
//! An error type is a standard error that can travel between threads, and a
//! variant that wraps another error names it as the source, so an
//! application can walk from the outermost error to the cause.

use std::error::Error;

use meneau_render::RenderError;
use meneau_text::TextError;
use meneau_window::WindowError;

/// Asserts that a type is a standard error that can travel between threads.
fn assert_error<T: Error + Send + Sync + 'static>() {}

#[test]
fn every_error_type_is_a_standard_error() {
    assert_error::<WindowError>();
}

#[test]
fn the_source_chain_reaches_the_cause() {
    let error = WindowError::from(RenderError::from(TextError::FontNotFound));
    let source = error.source().expect("the render error is the source");
    assert!(source.downcast_ref::<RenderError>().is_some());
    let cause = source.source().expect("the text error is the cause");
    assert!(cause.downcast_ref::<TextError>().is_some());
}
