//! Non-Windows placeholder for the Windows Snap Layouts module.
//!
//! Snap Layouts are a Windows 11 feature. The public option and handle method
//! exist everywhere so application chrome code stays portable; this module
//! simply accepts and ignores the rectangle.
//!
//! [`WindowOptions::unsupported_options`](crate::WindowOptions::unsupported_options)
//! reports the option on a platform that does not implement it.

use std::sync::Arc;

use meneau_core::Rect;
use winit::window::Window;

use crate::WindowError;

pub(crate) struct SnapLayout;

impl SnapLayout {
    pub(crate) fn new() -> Self {
        Self
    }

    pub(crate) fn set_button(&self, _button: Option<Rect>) {}
}

pub(crate) fn install(_window: &Window, _layout: &Arc<SnapLayout>) -> Result<(), WindowError> {
    Ok(())
}
