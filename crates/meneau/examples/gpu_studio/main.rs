//! Drag to orbit, right-click for menu, F5 to exercise shared-device recovery.
#![forbid(unsafe_code)]
mod mesh;
use meneau::{
    core::{Scene, SceneCommand as Cmd, SceneTextRun, kurbo::BezPath},
    desktop::{self, DesktopProgram, Graphics, Wake},
    kernel::*,
    render::{DeviceGeneration, GpuRenderer, GpuViewport, ViewportHandle},
    view::Region,
    window::{
        protocol::*,
        winit::{
            event::{ElementState, Ime, MouseButton, WindowEvent as Native},
            event_loop::EventLoopProxy,
            keyboard::{Key, NamedKey},
        },
    },
};
use mesh::Mesh;
use std::{collections::BTreeMap, time::Instant};
const PANEL: Color = Color::rgb(28, 37, 51);
const INK: Color = Color::rgb(221, 235, 244);
const ACCENT: Color = Color::rgb(89, 218, 193);
struct Panel {
    region: Region<()>,
    mesh: Mesh,
    id: Option<NodeId>,
    handle: ViewportHandle,
    scale: f64,
    drag: Option<f32>,
    menu: bool,
    tip: bool,
    ime: String,
    title: String,
    frames: usize,
    calls: usize,
    warm_calls: usize,
    pointer: Point,
    previous: Option<Instant>,
    intervals: Vec<u128>,
}
impl Panel {
    fn new() -> Self {
        Self {
            region: Region::new(RegionId(1), None),
            mesh: Default::default(),
            id: None,
            handle: Default::default(),
            scale: 1.,
            drag: None,
            menu: false,
            tip: false,
            ime: String::new(),
            title: "Scene 01".into(),
            frames: 0,
            calls: 0,
            warm_calls: 0,
            pointer: Point::new(0., 0.),
            previous: None,
            intervals: vec![],
        }
    }
}
struct Studio {
    device: Graphics,
    profile: bool,
    #[cfg(all(feature = "devtools", any(windows, unix)))]
    observer: Option<desktop::ipc::Server>,
    panels: BTreeMap<WindowKey, Panel>,
    proxy: Option<EventLoopProxy<Wake>>,
    smoke: bool,
    measure: bool,
    recovering: bool,
    placement: Vec<WindowCommand>,
}
// Use native desktop pixels, including negative coordinates on secondary monitors.
fn placement(value: &str) -> Result<Vec<WindowCommand>, String> {
    let invalid = || "expected --positions=x1,y1;x2,y2 in physical desktop pixels".to_owned();
    let (first, second) = value.split_once(';').ok_or_else(invalid)?;
    [(1, first), (2, second)]
        .into_iter()
        .map(|(id, pair)| {
            let (x, y) = pair.split_once(',').ok_or_else(invalid)?;
            let x = x.parse().map_err(|_| invalid())?;
            let y = y.parse().map_err(|_| invalid())?;
            Ok(WindowCommand(
                CommandId(id),
                WindowKey(id),
                NativeAction::Position(x, y),
            ))
        })
        .collect()
}
impl Studio {
    fn new(smoke: bool, measure: bool) -> Result<Self, String> {
        let placement = std::env::args()
            .find_map(|arg| arg.strip_prefix("--positions=").map(placement))
            .transpose()?
            .unwrap_or_default();
        let mut profile = std::env::args().any(|arg| arg == "--profile");
        #[cfg(all(feature = "devtools", any(windows, unix)))]
        let observer = std::env::args()
            .find_map(|arg| arg.strip_prefix("--inspect=").map(str::to_owned))
            .map(|name| desktop::ipc::Server::listen(&name, 120))
            .transpose()
            .map_err(|e| e.to_string())?;
        #[cfg(all(feature = "devtools", any(windows, unix)))]
        {
            profile |= observer.is_some();
        }
        profile &= !measure;
        let device = if profile {
            Graphics::profiled(DeviceGeneration(1))?
        } else {
            Graphics::new(DeviceGeneration(1))?
        };
        let info = device.info();
        println!(
            "Adapter {} {:?} {:?}",
            info.name, info.backend, info.device_type
        );
        let panels = BTreeMap::from([(WindowKey(1), Panel::new()), (WindowKey(2), Panel::new())]);
        Ok(Self {
            device,
            profile,
            #[cfg(all(feature = "devtools", any(windows, unix)))]
            observer,
            panels,
            proxy: None,
            smoke,
            measure,
            recovering: false,
            placement,
        })
    }
    fn lose(&mut self) {
        if let Some(proxy) = &self.proxy
            && !self.recovering
        {
            self.recovering = true;
            let _ = proxy.send_event(Wake::DeviceLost(self.device.generation));
        }
    }
}
fn fill(scene: &mut Scene, rect: Rect, c: Color, r: f32) {
    scene.push(Cmd::FillRect {
        rect,
        color: c,
        radius: [r; 2],
    })
}
fn label(scene: &mut Scene, x: f32, y: f32, text: &str, color: Color) {
    scene.push_text(SceneTextRun::new(Rect::new(x, y, 240., 22.), text, color));
}
fn overlays(scene: &mut Scene, b: Rect, p: &Panel) {
    let x = b.right() + 16.;
    label(scene, x, 22., "STUDIO", ACCENT);
    label(scene, x, 56., &p.title, INK);
    label(scene, x, 92., "Orbit camera", INK);
    label(scene, x, 116., "Drag mesh", ACCENT);
    label(scene, x, 156., "F5   Reset GPU", INK);
    label(scene, x, 210., "Vector curve", INK);
    let mut path = BezPath::new();
    path.move_to((x as f64, 293.));
    path.curve_to(
        (x as f64 + 28., 169.),
        (x as f64 + 83., 377.),
        (x as f64 + 132., 236.),
    );
    let rim = scene.add_path(path.clone());
    path.line_to((x as f64 + 132., 310.));
    path.line_to((x as f64, 310.));
    path.close_path();
    let area = scene.add_path(path);
    scene.push(Cmd::FillPath {
        path: area,
        color: Color::rgb(31, 75, 81),
    });
    scene.push(Cmd::StrokePath {
        path: rim,
        color: ACCENT,
        width: 2.5,
    });
    if p.tip {
        fill(
            scene,
            Rect::new(26., b.bottom() - 46., 160., 30.),
            PANEL,
            6.,
        );
        label(scene, 35., b.bottom() - 42., "Drag to rotate", INK)
    }
    if p.menu {
        fill(
            scene,
            Rect::new(36., 40., 190., 84.),
            Color::rgb(242, 246, 249),
            9.,
        );
        label(scene, 48., 54., "Reset camera", PANEL);
        label(scene, 48., 90., "Close menu", PANEL)
    }
    if !p.ime.is_empty() {
        fill(scene, Rect::new(52., 140., 192., 36.), ACCENT, 6.);
        label(scene, 60., 146., &p.ime, PANEL);
    }
}
impl DesktopProgram for Studio {
    fn windows(&self) -> WindowSet {
        self.panels
            .keys()
            .map(|&k| {
                (
                    k,
                    WindowDesc::new(
                        format!("GPU Studio  ·  {}", k.0),
                        if k.0 == 1 { (880, 510) } else { (680, 420) },
                    ),
                )
            })
            .collect()
    }
    fn commands(&mut self) -> Vec<WindowCommand> {
        std::mem::take(&mut self.placement)
    }
    fn monitor(&mut self, key: WindowKey, millihertz: Option<u32>) {
        // Keep both samples in one stable refresh configuration, including warm-up.
        if self.measure {
            for panel in self.panels.values_mut() {
                panel.frames = 0;
                panel.previous = None;
                panel.intervals.clear();
            }
        }
        if self.measure || self.smoke {
            println!("Window {} refresh {:?} mHz", key.0, millihertz)
        }
    }
    fn graphics(&self) -> Option<&Graphics> {
        Some(&self.device)
    }
    fn start(&mut self, proxy: EventLoopProxy<Wake>) {
        self.proxy = Some(proxy)
    }
    fn recover(&mut self) -> Result<(), String> {
        for p in self.panels.values_mut() {
            p.mesh.device_lost();
        }
        let next = DeviceGeneration(self.device.generation.0 + 1);
        self.device = if self.profile {
            Graphics::profiled(next)?
        } else {
            Graphics::new(next)?
        };
        for p in self.panels.values_mut() {
            p.mesh.device_restored(
                &self.device.device,
                &self.device.queue,
                self.device.generation,
            );
            p.region.invalidate();
        }
        self.recovering = false;
        Ok(())
    }
    fn observe(&mut self, e: WindowEvent) {
        match e {
            WindowEvent::Created(key, _, scale) | WindowEvent::ScaleFactorChanged(key, scale) => {
                if let Some(p) = self.panels.get_mut(&key) {
                    p.scale = scale;
                    p.region.invalidate()
                }
            }
            WindowEvent::CloseRequested(key) | WindowEvent::CreationFailed(key, _) => {
                self.panels.remove(&key);
            }
            _ => {}
        }
    }
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
        let r = k.viewport();
        let p = self
            .panels
            .get_mut(&k.window())
            .ok_or(ProjectionError::Unmounted)?;
        let generation = self.device.generation.0;
        let root = p.region.project(k, Some(DataVersion(generation)), |ui| {
            p.calls += 1;
            let mut viewport = NodeDesc::new(WidgetKind::Viewport);
            viewport.style.size = taffy::Size {
                width: taffy::Dimension::length((r.width - 196.).max(1.)),
                height: taffy::Dimension::length((r.height - 24.).max(1.)),
            };
            viewport.props.viewport = Some((1, generation));
            viewport.props.radius = 24.;
            viewport.props.ink = ACCENT;
            viewport.props.transform = core::kurbo::Affine::translate((12., 12.));
            let child = ui.node(viewport, []);
            let mut d = NodeDesc::new(WidgetKind::Container);
            d.style.size = taffy::Size {
                width: taffy::Dimension::length(r.width),
                height: taffy::Dimension::length(r.height),
            };
            d.props.fill = PANEL;
            ui.node(d, [child])
        })?;
        p.id = k.node(root).and_then(|n| n.children.first().copied());
        Ok(())
    }
    fn input(&mut self, k: &mut Kernel, e: &Native, _: Option<Delivery>) {
        let Some(p) = self.panels.get_mut(&k.window()) else {
            return;
        };
        let Some(id) = p.id else { return };
        match e {
            Native::Resized(_) => p.region.invalidate(),
            Native::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::F5) =>
            {
                self.lose()
            }
            Native::Focused(false) => {
                p.drag = None;
                p.ime.clear();
            }
            Native::Ime(Ime::Preedit(t, _)) => p.ime = t.clone(),
            Native::Ime(Ime::Commit(t)) => {
                p.title = t.clone();
                p.ime.clear();
            }
            Native::Ime(Ime::Disabled) => p.ime.clear(),
            Native::MouseInput {
                button: MouseButton::Right,
                state: ElementState::Pressed,
                ..
            } => p.menu = !p.menu,
            Native::MouseInput {
                state: ElementState::Released,
                ..
            } => p.drag = None,
            Native::CursorLeft { .. } => p.tip = false,
            Native::CursorMoved { position, .. } => {
                let pt = Point::new((position.x / p.scale) as f32, (position.y / p.scale) as f32);
                p.pointer = pt;
                p.tip = k.hit_test(pt) == Some(id);
                if k.capture() == Some(id)
                    && !p.menu
                    && let Some(local) = k.local_point(id, pt)
                    && let Some(last) = p.drag.replace(local.x)
                {
                    p.mesh.angle += (local.x - last) * 0.012;
                }
            }
            Native::MouseInput {
                state: ElementState::Pressed,
                ..
            } if p.menu => {
                if Rect::new(36., 40., 190., 42.).contains(p.pointer.x, p.pointer.y) {
                    p.mesh.angle = 0.;
                }
                p.menu = false
            }
            _ => {}
        }
    }
    fn animate(&mut self, k: &mut Kernel) -> bool {
        let Some(p) = self.panels.get_mut(&k.window()) else {
            return false;
        };
        p.handle.request_frame();
        p.handle.take_frame() && p.id.is_some_and(|id| k.mark_viewport_dirty(id))
    }
    fn compose(
        &mut self,
        k: &Kernel,
        gpu: &mut GpuRenderer,
        scene: &mut Scene,
        scale: f32,
    ) -> Result<(), String> {
        let p = self.panels.get_mut(&k.window()).ok_or("missing window")?;
        let b =
            p.id.and_then(|id| k.node(id))
                .ok_or("unmounted viewport")?
                .bounds;
        if p.drag.is_none() {
            p.mesh.angle += 0.012;
        }
        gpu.draw_viewport(1, self.device.generation, b, scale, 0, &mut p.mesh)
            .map_err(|e| e.to_string())?;
        overlays(scene, b, p);
        Ok(())
    }
    #[cfg(all(feature = "devtools", any(windows, unix)))]
    fn inspect(&mut self, k: &Kernel, t: &FrameTraceRecord) {
        if let Some(server) = &self.observer {
            server.observe_workspace(k, t)
        }
    }
    fn presented(&mut self, t: &FrameTraceRecord) -> bool {
        let p = self.panels.get_mut(&t.window).expect("active window");
        p.frames += 1;
        if self.profile && (self.smoke || p.frames.is_multiple_of(120)) {
            for v in &t.diagnostics.viewports {
                println!(
                    "Window {} frame {} viewport {} generation {} CPU {} us GPU {:?} ns",
                    t.window.0, v.frame, v.viewport, v.generation, v.cpu_us, v.gpu_ns
                );
            }
        }
        if self.smoke && p.frames <= 5 {
            println!(
                "window {} frame {} generation {}",
                t.window.0, p.frames, self.device.generation.0
            )
        }

        if self.measure {
            if p.frames == 30 {
                p.warm_calls = p.calls
            }
            let now = Instant::now();
            if let Some(last) = p.previous.replace(now)
                && p.frames > 30
            {
                p.intervals.push(now.duration_since(last).as_micros())
            }
            if self.panels.values().all(|p| p.intervals.len() >= 240) {
                for (key, p) in &mut self.panels {
                    p.intervals.sort_unstable();
                    let n = p.intervals.len();
                    println!(
                        "Window {} samples {} P50 {} P95 {} P99 {} max {} us, steady view calls {}, prepares {}",
                        key.0,
                        n,
                        p.intervals[n / 2],
                        p.intervals[(n * 95).div_ceil(100) - 1],
                        p.intervals[(n * 99).div_ceil(100) - 1],
                        p.intervals[n - 1],
                        p.calls - p.warm_calls,
                        p.mesh.prepares
                    );
                }
                return true;
            }
        }
        if self.smoke && self.panels.values().all(|p| p.frames >= 3) {
            if self.device.generation.0 == 1 {
                self.lose()
            } else if self
                .panels
                .values()
                .all(|p| p.mesh.prepares >= 2 && (!self.profile || p.frames >= 6))
            {
                for (key, p) in &self.panels {
                    println!(
                        "Window {} generation {} frames {} loss {} view calls {}",
                        key.0, self.device.generation.0, p.frames, p.mesh.losses, p.calls
                    )
                }
                return true;
            }
        }
        false
    }
}
fn main() -> Result<(), String> {
    let flag = |f: &str| std::env::args().any(|s| s == f);
    desktop::run(
        Studio::new(flag("--smoke"), flag("--measure"))?,
        AppExitPolicy::OnLastWindowClosed,
    )
}

#[cfg(test)]
mod tests;
