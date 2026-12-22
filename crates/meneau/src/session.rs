//! UI-thread state common to desktop, deterministic tests and automation.
use crate::{AppHandle, WindowId, frame_pipeline::FramePipeline};
use meneau_core::Rect;
use meneau_ui::runtime::{AnyView, AppContext, TextMeasurer, WindowContext, WindowScope};

pub(crate) struct Session {
    pub app: AppContext,
    pub handle: AppHandle,
}

impl Session {
    pub fn new(mut app: AppContext) -> Self {
        let handle = AppHandle::new(app.wake_handle());
        app.set_global(handle.clone());
        Self { app, handle }
    }

    pub fn open(&mut self, id: WindowId) -> WindowScope {
        let scope = self.app.open_window_scope();
        self.handle.register(id);
        scope
    }

    pub fn close(&mut self, id: WindowId, scope: WindowScope, window: &mut WindowContext) {
        window.unmount(&mut self.app);
        self.handle.remove(id);
        self.app.close_window_scope(scope);
    }

    pub fn prepare(
        &mut self,
        window: &mut WindowContext,
        root: &AnyView,
        fonts: &mut dyn TextMeasurer,
        pipeline: &mut FramePipeline,
        viewport: Rect,
    ) {
        // Keep redraw requests raised during preparation pending for the next turn.
        self.app.clear_frame_dirty();
        let output = window.render_root_incremental(root, &mut self.app, fonts);
        pipeline.prepare(output, window.scale_factor(), viewport);
        #[cfg(feature = "devtools")]
        window.finish_inspector_frame(&pipeline.report);
    }

    pub fn present(
        &mut self,
        window: &mut WindowContext,
        pipeline: &mut FramePipeline,
        success: bool,
    ) -> bool {
        let Some(token) = pipeline.token.take() else {
            return false;
        };
        if success {
            window.acknowledge_frame(&mut self.app, token);
            pipeline.presented();
        } else {
            window.retry_frame(&mut self.app, token);
        }
        success
    }
}
