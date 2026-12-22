//! The render error types follow the same strategy.
//!
//! An error type is a standard error that can travel between threads, and a
//! variant that wraps another error names it as the source, so an
//! application can walk from the outermost error to the cause.

use std::error::Error;

use meneau_render::RenderError;
use meneau_text::TextError;

/// Asserts that a type is a standard error that can travel between threads.
fn assert_error<T: Error + Send + Sync + 'static>() {}

#[test]
fn every_error_type_is_a_standard_error() {
    assert_error::<RenderError>();
}

#[test]
fn a_wrapped_text_error_is_the_source() {
    let error = RenderError::from(TextError::FontNotFound);
    let source = error.source().expect("the text error is the source");
    assert!(source.downcast_ref::<TextError>().is_some());
}
