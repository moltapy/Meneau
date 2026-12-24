//! Optional GPU timestamp pairs with nonblocking, generation-local readback.
use super::GpuRenderer;
use meneau_core::ViewportTiming;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
use wgpu::{Buffer, BufferUsages as Usage, CommandEncoder, Device, QuerySet};

struct Slot {
    query: QuerySet,
    resolve: Buffer,
    buffer: Buffer,
    state: Arc<AtomicU8>,
    pending: Option<ViewportTiming>,
}
impl Slot {
    fn new(device: &Device) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewport time"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            query: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("viewport time"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(Usage::COPY_SRC | Usage::QUERY_RESOLVE),
            buffer: buffer(Usage::MAP_READ | Usage::COPY_DST),
            state: Arc::new(AtomicU8::new(0)),
            pending: None,
        }
    }
    fn take(&mut self, period: f32) -> Option<ViewportTiming> {
        let state = self.state.swap(0, Ordering::Acquire);
        if state == 0 {
            return None;
        }
        let mut sample = self.pending.take()?;
        if state == 1 {
            if let Ok(bytes) = self.buffer.slice(..).get_mapped_range() {
                let pair = bytes.as_chunks::<8>().0;
                if let [start, end] = pair {
                    sample.gpu_ns = u64::from_le_bytes(*end)
                        .checked_sub(u64::from_le_bytes(*start))
                        .map(|ticks| (ticks as f64 * f64::from(period)).round() as u64);
                }
            }
            self.buffer.unmap();
        }
        Some(sample)
    }
}
pub(super) struct Profile {
    frame: u64,
    clock: Box<dyn Fn() -> Duration + Send + Sync>,
    slots: Vec<Slot>,
    completed: Vec<ViewportTiming>,
}
impl GpuRenderer {
    /// Request these optional features together when opening a profiling device.
    pub fn timestamp_features() -> wgpu::Features {
        wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
    }
    /// Start or advance a profiling session. Supply the host's monotonic clock.
    /// No query features are required for host-only measurements.
    pub fn begin_viewport_trace(
        &mut self,
        frame: u64,
        clock: impl Fn() -> Duration + Send + Sync + 'static,
    ) {
        let p = self.profile.get_or_insert_with(|| {
            Box::new(Profile {
                frame,
                clock: Box::new(clock),
                slots: Vec::new(),
                completed: Vec::new(),
            })
        });
        p.frame = frame;
        if !p.slots.is_empty() {
            let _ = self.device.poll(wgpu::PollType::Poll);
            let period = self.queue.get_timestamp_period();
            for slot in &mut p.slots {
                if let Some(sample) = slot.take(period)
                    && p.completed.len() < 32
                {
                    p.completed.push(sample);
                }
            }
        }
    }
    /// Return completed measurements without waiting on the GPU.
    pub fn take_viewport_timings(&mut self) -> Vec<ViewportTiming> {
        self.profile
            .as_mut()
            .map(|p| std::mem::take(&mut p.completed))
            .unwrap_or_default()
    }
}
impl Profile {
    pub(super) fn start(
        &mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
    ) -> (Option<usize>, Duration) {
        let mut index = None;
        if device
            .features()
            .contains(GpuRenderer::timestamp_features())
        {
            index = self.slots.iter().position(|s| s.pending.is_none());
            if index.is_none() && self.slots.len() < 8 {
                index = Some(self.slots.len());
                self.slots.push(Slot::new(device));
            }
            if let Some(i) = index {
                encoder.write_timestamp(&self.slots[i].query, 0);
            }
        }
        (index, (self.clock)())
    }
    pub(super) fn end(
        &mut self,
        encoder: &mut CommandEncoder,
        viewport: u64,
        generation: u64,
        (index, start): (Option<usize>, Duration),
    ) {
        let cpu_us = (self.clock)().saturating_sub(start).as_micros() as u64;
        let sample = ViewportTiming {
            frame: self.frame,
            viewport,
            generation,
            cpu_us,
            gpu_ns: None,
        };
        if let Some(i) = index {
            let s = &mut self.slots[i];
            encoder.write_timestamp(&s.query, 1);
            encoder.resolve_query_set(&s.query, 0..2, &s.resolve, 0);
            encoder.copy_buffer_to_buffer(&s.resolve, 0, &s.buffer, 0, 16);
            let state = s.state.clone();
            encoder.map_buffer_on_submit(&s.buffer, wgpu::MapMode::Read, .., move |result| {
                state.store(if result.is_ok() { 1 } else { 2 }, Ordering::Release);
            });
            s.pending = Some(sample);
        } else if self.completed.len() < 32 {
            self.completed.push(sample);
        }
    }
}
