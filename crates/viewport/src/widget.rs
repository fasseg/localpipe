//! The viewer as a part of the interface: turns the mouse into camera moves, and has the
//! renderer of the window draw the model.
//!
//! The camera belongs to the application. The viewer draws the one it is given and reports
//! every change; between two reports it only remembers what the mouse is doing.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;

use iced::advanced::graphics::Viewport;
use iced::advanced::mouse::{self, Button, Interaction, ScrollDelta, click};
use iced::widget::shader::{self, Action};
use iced::{Event, Point, Rectangle, Size, keyboard, wgpu, window};
use lp_core::rig::{Joint, Joints};

use crate::camera::Eye;
use crate::gpu::{self, Output, Renderer, Shot, Target};
use crate::joints::{self, Active, Grip, Scene};
use crate::{Camera, JointEvent, Model, Shading, View};

/// Wheels that report pixels instead of steps: this many pixels make one step.
const PIXELS_PER_STEP: f32 = 50.0;
/// Without a graphics card behind the window, nothing ever gets ready. The viewer stops
/// asking for new frames after this many.
const PATIENCE: u8 = 3;
/// A press and a release of the mouse are a click if it moved no further than this between
/// them, in logical pixels.
const CLICK: f32 = 3.0;

pub struct Viewer<'a, Message> {
    pub model: Model,
    pub camera: Camera,
    pub view: View,
    pub on_camera: Box<dyn Fn(Camera) -> Message + 'a>,
    pub handles: Option<Handles<'a, Message>>,
}

/// The joints of a character, for a viewer that shows them and lets the user move them.
pub struct Handles<'a, Message> {
    pub joints: Joints,
    pub chosen: Option<Joint>,
    pub on_joint: Box<dyn Fn(JointEvent) -> Message + 'a>,
}

pub struct State {
    /// Tells the viewers of a page apart in the renderer.
    id: u64,
    drag: Option<Drag>,
    last_click: Option<mouse::Click>,
    cursor: Point,
    shift: bool,
    control: bool,
    /// The joint under the cursor.
    hover: Option<Joint>,
    /// The joint that is being dragged.
    grip: Option<Grip>,
    /// Where the left button went down next to all joints, until the mouse moves away.
    click: Option<Point>,
    /// The camera that was reported last, until the application had the chance to hand it
    /// back. Several turns of the wheel can arrive before that.
    reported: Option<Camera>,
    /// The model that was shown last.
    model: u64,
    waited: u8,
    progress: Arc<Progress>,
}

/// What the renderer tells the viewer about its model.
#[derive(Debug)]
struct Progress {
    /// The renderer of the window draws with a graphics card.
    seen: AtomicBool,
    /// The model is still on its way to the graphics card.
    loading: AtomicBool,
}

struct Drag {
    button: Button,
    hand: Hand,
    /// Where the cursor and the camera were when the drag began. Every move starts from
    /// there, so the way back with the mouse is the way back with the camera.
    from: Point,
    camera: Camera,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hand {
    Turn,
    Move,
    /// Moves the texture in the flat view.
    Slide,
}

impl Default for State {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let progress = Progress { seen: AtomicBool::new(false), loading: AtomicBool::new(true) };
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            drag: None,
            last_click: None,
            cursor: Point::ORIGIN,
            shift: false,
            control: false,
            hover: None,
            grip: None,
            click: None,
            reported: None,
            model: 0,
            waited: 0,
            progress: Arc::new(progress),
        }
    }
}

impl State {
    /// The joints that stand out when the application has chosen `chosen`.
    pub fn active(&self, chosen: Option<Joint>) -> Active {
        Active { chosen, hovered: self.grip.map(|grip| grip.joint).or(self.hover) }
    }
}

impl<Message> Viewer<'_, Message> {
    fn flat(&self) -> bool {
        self.view.shading == Shading::Uv
    }

    fn report(&self, state: &mut State, camera: Camera) -> Option<Action<Message>> {
        let changed = state.reported.unwrap_or(self.camera) != camera;
        state.reported = Some(camera);
        let captured = Action::capture();
        Some(if changed {
            Action::publish((self.on_camera)(camera)).and_capture()
        } else {
            captured
        })
    }

    /// The joints, if they are shown: not in the flat view, where there is no space.
    fn handles(&self) -> Option<&Handles<'_, Message>> {
        self.handles.as_ref().filter(|_| !self.flat())
    }

    fn eye(&self, camera: Camera, size: Size) -> Eye {
        camera.eye(self.model.0.stand(self.view.level).subject, size)
    }

    /// What a joint is moved in. Models are sorted for lines of sight when the first joint is
    /// taken; a large one takes a moment.
    fn scene(&self, camera: Camera, size: Size) -> Scene<'_> {
        let (data, level) = (&self.model.0, self.view.level);
        let subject = data.stand(level).subject;
        Scene { tree: data.tree(level), subject, eye: camera.eye(subject, size), size }
    }

    /// The joint that a press at `cursor` would take.
    fn joint_at(&self, camera: Camera, bounds: Rectangle, cursor: Point) -> Option<Joint> {
        let handles = self.handles().filter(|_| bounds.contains(cursor))?;
        let places =
            joints::on_screen(&handles.joints, &self.eye(camera, bounds.size()), bounds.size());
        joints::at(&places, cursor - (bounds.position() - Point::ORIGIN), handles.chosen)
    }

    /// Takes the joint at `cursor` into the hand.
    fn take(
        &self,
        state: &mut State,
        camera: Camera,
        bounds: Rectangle,
        cursor: Point,
    ) -> Option<Action<Message>> {
        let handles = self.handles()?;
        let joint = self.joint_at(camera, bounds, cursor)?;
        let place = handles.joints.get(joint).into();
        let cursor = cursor - (bounds.position() - Point::ORIGIN);
        let grip = Grip::new(joint, place, cursor, &self.scene(camera, bounds.size()))?;
        (state.grip, state.hover) = (Some(grip), Some(joint));
        (state.drag, state.click, state.last_click) = (None, None, None);
        Some(Action::publish((handles.on_joint)(JointEvent::Choose(Some(joint)))).and_capture())
    }

    /// Moves the joint in the hand with the cursor. Returns what to tell the application.
    fn carry(
        &self,
        state: &mut State,
        camera: Camera,
        bounds: Rectangle,
        cursor: Point,
    ) -> Option<Message> {
        let (handles, grip) = self.handles().zip(state.grip.as_mut())?;
        let before = grip.place;
        let cursor = cursor - (bounds.position() - Point::ORIGIN);
        grip.move_to(cursor, state.control, &self.scene(camera, bounds.size()));
        (grip.place != before)
            .then(|| (handles.on_joint)(JointEvent::Place(grip.joint, grip.place.array())))
    }

    /// Looks which joint is under the cursor now.
    fn hover(
        &self,
        state: &mut State,
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<Action<Message>> {
        let hover = self.joint_at(camera, bounds, state.cursor);
        (std::mem::replace(&mut state.hover, hover) != hover).then(Action::request_redraw)
    }

    /// Keeps the window drawing while the model is on its way to the graphics card.
    fn wait(&self, state: &mut State) -> Option<Action<Message>> {
        if state.model != self.model.0.id {
            state.model = self.model.0.id;
            state.waited = 0;
            state.progress.loading.store(true, Ordering::Relaxed);
        }
        if !state.progress.loading.load(Ordering::Relaxed) {
            return None;
        }
        if !state.progress.seen.load(Ordering::Relaxed) {
            if state.waited >= PATIENCE {
                return None;
            }
            state.waited += 1;
        }
        Some(Action::request_redraw())
    }
}

impl<Message> shader::Program<Message> for Viewer<'_, Message> {
    type State = State;
    type Primitive = Frame;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let camera = state.reported.unwrap_or(self.camera);
        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                // By now the application has seen every report.
                state.reported = None;
                self.wait(state)
            }
            Event::Window(window::Event::Unfocused) => {
                (state.drag, state.click) = (None, None);
                state.grip.take().map(|_| Action::request_redraw())
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                (state.shift, state.control) = (modifiers.shift(), modifiers.control());
                // With or without the key, the joint in the hand belongs somewhere else.
                let cursor = state.cursor;
                self.carry(state, camera, bounds, cursor).map(Action::publish)
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let position = cursor.position_over(bounds)?;
                state.cursor = position;
                if state.grip.is_some() {
                    return Some(Action::capture());
                }
                if *button == Button::Left && !state.shift {
                    if let Some(taken) = self.take(state, camera, bounds, position) {
                        return Some(taken);
                    }
                    state.click = Some(position);
                }
                if *button == Button::Left {
                    let click = mouse::Click::new(position, Button::Left, state.last_click);
                    state.last_click = Some(click);
                    if click.kind() == click::Kind::Double {
                        state.drag = None;
                        return self.report(state, camera.fitted());
                    }
                }
                let hand = match button {
                    _ if self.flat() => Hand::Slide,
                    Button::Left if !state.shift => Hand::Turn,
                    Button::Left | Button::Middle | Button::Right => Hand::Move,
                    _ => return None,
                };
                state.drag = Some(Drag { button: *button, hand, from: position, camera });
                Some(Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                state.cursor = *position;
                if state.click.is_some_and(|from| from.distance(*position) > CLICK) {
                    state.click = None;
                }
                if state.grip.is_some() {
                    let moved = self.carry(state, camera, bounds, *position);
                    return Some(moved.map_or_else(Action::capture, Action::publish).and_capture());
                }
                let Some(drag) = state.drag.as_ref() else {
                    return self.hover(state, camera, bounds);
                };
                let by = *position - drag.from;
                let camera = match drag.hand {
                    Hand::Turn => drag.camera.turned(by),
                    Hand::Move => drag.camera.moved(by, bounds.size()),
                    Hand::Slide => drag.camera.flat_moved(by, bounds.size()),
                };
                self.report(state, camera)
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.hover.take().map(|_| Action::request_redraw())
            }
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                if *button == Button::Left && state.grip.take().is_some() {
                    self.hover(state, camera, bounds);
                    return Some(Action::request_redraw());
                }
                if state.drag.as_ref().is_some_and(|drag| drag.button == *button) {
                    state.drag = None;
                }
                // A click next to all joints lets go of the chosen one.
                let clicked = state.click.take().filter(|_| *button == Button::Left);
                let handles = self.handles().filter(|_| clicked.is_some())?;
                self.hover(state, camera, bounds);
                Some(Action::publish((handles.on_joint)(JointEvent::Choose(None))))
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let position = cursor.position_in(bounds)?;
                let steps = match delta {
                    ScrollDelta::Lines { y, .. } => *y,
                    ScrollDelta::Pixels { y, .. } => *y / PIXELS_PER_STEP,
                };
                let camera = if self.flat() {
                    camera.flat_zoomed_at(steps, position, bounds.size())
                } else {
                    camera.zoomed_at(steps, position, bounds.size())
                };
                // A drag that is going on continues from the new distance.
                if let Some(drag) = &mut state.drag {
                    (drag.from, drag.camera) = (state.cursor, camera);
                }
                self.report(state, camera)
            }
            _ => None,
        }
    }

    fn draw(&self, state: &State, _cursor: mouse::Cursor, _bounds: Rectangle) -> Frame {
        Frame {
            viewer: state.id,
            model: self.model.clone(),
            camera: self.camera,
            view: self.view,
            joints: self.handles().map(|handles| (handles.joints, state.active(handles.chosen))),
            progress: state.progress.clone(),
        }
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Interaction {
        match &state.drag {
            _ if state.grip.is_some() => Interaction::Grabbing,
            Some(Drag { hand: Hand::Move, .. }) => Interaction::Move,
            Some(_) => Interaction::Grabbing,
            None if state.hover.is_some() && cursor.is_over(bounds) => Interaction::Pointer,
            None if cursor.is_over(bounds) => Interaction::Grab,
            None => Interaction::None,
        }
    }
}

/// What one viewer shows in one frame of the window.
#[derive(Debug)]
pub struct Frame {
    viewer: u64,
    model: Model,
    camera: Camera,
    view: View,
    /// The joints that are drawn over the model, and which of them stand out.
    joints: Option<(Joints, Active)>,
    progress: Arc<Progress>,
}

/// Everything the renderer of the window keeps for all viewers.
pub struct Viewers {
    renderer: Renderer,
    /// The models that are shown, by their id.
    models: HashMap<u64, Loaded>,
    /// The pictures of the viewers on the page, by the id of the viewer.
    showing: HashMap<u64, Showing>,
}

struct Loaded {
    /// Filled by a thread of its own, so that the window never waits for a model.
    on_card: Arc<OnceLock<gpu::Model>>,
    used: bool,
}

struct Showing {
    target: Target,
    used: bool,
    /// The scene is drawn anew in this frame.
    fresh: bool,
    /// The target holds a picture. While another model is on its way, the last one stays.
    painted: bool,
}

impl shader::Pipeline for Viewers {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let renderer = Renderer::new(device, queue, Output::Window(format));
        Self { renderer, models: HashMap::new(), showing: HashMap::new() }
    }

    /// Called after every frame: frees what no viewer has shown in it.
    fn trim(&mut self) {
        self.models.retain(|_, loaded| std::mem::take(&mut loaded.used));
        self.showing.retain(|_, showing| std::mem::take(&mut showing.used));
    }
}

impl Viewers {
    /// The model on the graphics card, if it has arrived there. The first call sends it.
    fn model(&mut self, model: &Model, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        let loaded = self.models.entry(model.0.id).or_insert_with(|| {
            let on_card = Arc::new(OnceLock::new());
            let upload = {
                let (device, queue, uploader) =
                    (device.clone(), queue.clone(), self.renderer.uploader.clone());
                let (model, on_card) = (model.clone(), on_card.clone());
                move || drop(on_card.set(uploader.upload(&device, &queue, &model.0)))
            };
            if thread::Builder::new().name("model upload".into()).spawn(upload).is_err() {
                // No thread to be had: better a short pause than no model.
                let _ = on_card.set(self.renderer.uploader.upload(device, queue, &model.0));
            }
            Loaded { on_card, used: true }
        });
        loaded.used = true;
        loaded.on_card.get().is_some()
    }
}

impl shader::Primitive for Frame {
    type Pipeline = Viewers;

    fn prepare(
        &self,
        viewers: &mut Viewers,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        self.progress.seen.store(true, Ordering::Relaxed);
        let arrived = viewers.model(&self.model, device, queue);
        self.progress.loading.store(!arrived, Ordering::Relaxed);

        let ratio = viewport.scale_factor();
        let limit = device.limits().max_texture_dimension_2d as f32;
        let pixels = |length: f32| (length * ratio).round().clamp(0.0, limit) as u32;
        let size = (pixels(bounds.width), pixels(bounds.height));
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let showing = match viewers.showing.get_mut(&self.viewer) {
            Some(showing) if showing.target.size() == size => showing,
            _ => {
                let target = Target::new(&viewers.renderer, device, size);
                let showing = Showing { target, used: true, fresh: false, painted: false };
                viewers.showing.entry(self.viewer).insert_entry(showing).into_mut()
            }
        };
        showing.used = true;
        showing.fresh = arrived;
        showing.painted |= arrived;
        if arrived {
            let (camera, view, size) = (self.camera, self.view, bounds.size());
            let shot = Shot { camera, view, size, ratio };
            showing.target.set_scene(queue, &shot.scene(&self.model.0));
            let marks = self.joints.as_ref().map(|(joints, active)| {
                let eye = camera.eye(self.model.0.stand(view.level).subject, size);
                joints::marks(joints, *active, &eye, size, ratio)
            });
            showing.target.set_marks(device, queue, &marks.unwrap_or_default());
        }
        // On whole pixels, so that the picture is copied and not blurred.
        let corner = [(bounds.x * ratio).round(), (bounds.y * ratio).round()];
        showing.target.set_place(&viewers.renderer, queue, corner, 1);
    }

    fn render(
        &self,
        viewers: &Viewers,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip_bounds: &Rectangle<u32>,
    ) {
        let Some(showing) = viewers.showing.get(&self.viewer).filter(|showing| showing.used) else {
            return;
        };
        let model = viewers.models.get(&self.model.0.id).and_then(|loaded| loaded.on_card.get());
        if let Some(model) = model.filter(|_| showing.fresh) {
            showing.target.draw(&viewers.renderer, encoder, model, &self.view);
        }
        if showing.painted {
            let clip = [clip_bounds.x, clip_bounds.y, clip_bounds.width, clip_bounds.height];
            showing.target.composite(&viewers.renderer, encoder, target, Some(clip), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use iced::Size;
    use iced::widget::shader::{Pipeline, Primitive};

    use super::*;
    use crate::tests::plain_ball;
    use lp_core::Movement;
    use lp_core::rig::Joints;

    /// The frames of a page that the renderer of a window is given, one after the other.
    struct Window {
        device: wgpu::Device,
        queue: wgpu::Queue,
        viewers: Viewers,
        size: Size<u32>,
        screen: wgpu::TextureView,
        /// How the models are shown, and the joints that are drawn over them.
        view: View,
        joints: Option<(Joints, Active)>,
    }

    impl Window {
        fn new(size: Size<u32>) -> Option<Self> {
            let Some((device, queue)) = crate::picture::device() else {
                eprintln!("skipped: no graphics driver");
                return None;
            };
            let format = wgpu::TextureFormat::Bgra8Unorm;
            let viewers = Viewers::new(&device, &queue, format);
            let screen = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("a window for tests"),
                size: wgpu::Extent3d {
                    width: size.width,
                    height: size.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let screen = screen.create_view(&wgpu::TextureViewDescriptor::default());
            Some(Self { device, queue, viewers, size, screen, view: View::default(), joints: None })
        }

        /// One frame with the given viewers, each showing a model in a strip of its own
        /// width. Returns whether all models have arrived on the graphics card.
        fn frame(&mut self, shown: &[(u64, &Model, f32)]) -> bool {
            let viewport = Viewport::with_physical_size(self.size, 1.0);
            let mut encoder =
                self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let mut arrived = true;
            for (viewer, model, width) in shown {
                let progress =
                    Progress { seen: AtomicBool::new(false), loading: AtomicBool::new(true) };
                let frame = Frame {
                    viewer: *viewer,
                    model: (*model).clone(),
                    camera: Camera::default(),
                    view: self.view,
                    joints: self.joints,
                    progress: Arc::new(progress),
                };
                let bounds =
                    Rectangle::new(Point::ORIGIN, Size::new(*width, self.size.height as f32));
                frame.prepare(&mut self.viewers, &self.device, &self.queue, &bounds, &viewport);
                let clip =
                    Rectangle { x: 0, y: 0, width: self.size.width, height: self.size.height };
                frame.render(&self.viewers, &mut encoder, &self.screen, &clip);
                assert!(frame.progress.seen.load(Ordering::Relaxed));
                arrived &= !frame.progress.loading.load(Ordering::Relaxed);
            }
            self.queue.submit([encoder.finish()]);
            self.viewers.trim();
            arrived
        }

        fn settle(&mut self, shown: &[(u64, &Model, f32)]) {
            for _ in 0..2000 {
                if self.frame(shown) {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("the models never arrived");
        }

        fn kept(&self) -> (usize, usize) {
            (self.viewers.models.len(), self.viewers.showing.len())
        }
    }

    #[test]
    fn models_stay_on_the_graphics_card_exactly_as_long_as_they_are_shown() {
        let Some(mut window) = Window::new(Size::new(400, 100)) else { return };
        let (one, other) = (plain_ball([0.5; 3], 0.0, 0.5), plain_ball([0.5; 3], 1.0, 0.5));

        // The first frame sends the model on its way and does not wait for it.
        window.frame(&[(1, &one, 200.0)]);
        assert_eq!(window.kept(), (1, 1));
        window.settle(&[(1, &one, 200.0)]);
        // Frame after frame it is the same copy.
        let copy = window.viewers.models[&one.0.id].on_card.clone();
        window.frame(&[(1, &one, 200.0)]);
        assert!(Arc::ptr_eq(&copy, &window.viewers.models[&one.0.id].on_card));

        // Two viewers of one model share it; each has a picture of its own.
        window.settle(&[(1, &one, 200.0), (2, &one, 120.0), (3, &other, 120.0)]);
        assert_eq!(window.kept(), (2, 3));
        assert_eq!(window.viewers.showing[&2].target.size(), (120, 100));

        // A viewer that changes its size gets a new picture, one that gets another model
        // keeps its last picture until the new model is there.
        window.frame(&[(1, &one, 300.0), (3, &one, 120.0)]);
        assert_eq!(window.kept(), (1, 2));
        assert_eq!(window.viewers.showing[&1].target.size(), (300, 100));
        assert!(window.viewers.showing[&3].painted);

        // The page is left: everything goes.
        window.frame(&[]);
        assert_eq!(window.kept(), (0, 0));
        assert_eq!(Arc::strong_count(&copy), 1, "something still holds the model");
        // And comes back when the model is shown again.
        window.settle(&[(7, &one, 200.0)]);
        assert_eq!(window.kept(), (1, 1));
    }

    /// Not a check but a stopwatch for a large model:
    /// `LP_MEASURE=model.glb cargo test -p lp-viewport measure -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement, run by hand"]
    fn measure_a_large_model() {
        let Some(path) = std::env::var_os("LP_MEASURE") else {
            eprintln!("skipped: LP_MEASURE names no model");
            return;
        };
        let size = Size::new(1600, 1000);
        let Some(mut window) = Window::new(size) else { return };
        let started = Instant::now();
        let model = Model::load(Path::new(&path)).expect("the model should load");
        let loaded = started.elapsed();
        let shown = [(1, &model, size.width as f32)];

        // While the model is on its way, the frames of the window must stay short.
        let sent = Instant::now();
        let (mut frames, mut longest) = (0, Duration::ZERO);
        loop {
            let frame = Instant::now();
            let arrived = window.frame(&shown);
            (frames, longest) = (frames + 1, longest.max(frame.elapsed()));
            if arrived {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let sent = sent.elapsed();

        let device = window.device.clone();
        let (each, busy) = stopwatch(&mut window, &shown, &device, |_, _| ());
        let level = &model.levels()[0];
        eprintln!("{} triangles, textures up to {:?}", level.triangles, model.texture_size());
        eprintln!("read and decoded in {loaded:.0?}");
        eprintln!(
            "on the graphics card after {sent:.0?} and {frames} frames, the longest of them {longest:.1?}"
        );
        eprintln!(
            "then {each:.2?} a frame of {} by {}, {busy:.2?} of it on the thread of the window",
            size.width, size.height
        );
        if !model.has_skeleton() {
            return;
        }
        // A character that walks: new bones for every frame, at sixty frames a second.
        let walk = |window: &mut Window, frame: u32| {
            let act = Movement::find("walk").unwrap().into();
            window.view = View { act, time: frame as f32 / 60.0, ..View::default() };
        };
        let (each, busy) = stopwatch(&mut window, &shown, &device, walk);
        eprintln!("walking {each:.2?} a frame, {busy:.2?} of it on the thread of the window");
        // And with all joints drawn over it.
        window.joints = Some((Joints::new(|_| [0.0, 1.0, 0.0]), Active::default()));
        let (each, busy) = stopwatch(&mut window, &shown, &device, walk);
        eprintln!("with joints {each:.2?} a frame, {busy:.2?} of it on the thread of the window");
    }

    /// How long a frame takes on average, and how much of that the thread of the window is
    /// busy. `before` sets up each frame.
    fn stopwatch(
        window: &mut Window,
        shown: &[(u64, &Model, f32)],
        device: &wgpu::Device,
        before: impl Fn(&mut Window, u32),
    ) -> (Duration, Duration) {
        const FRAMES: u32 = 200;
        let wait =
            || device.poll(wgpu::PollType::wait_indefinitely()).expect("the graphics card answers");
        wait();
        let drawing = Instant::now();
        let mut busy = Duration::ZERO;
        for frame in 0..FRAMES {
            let started = Instant::now();
            before(window, frame);
            window.frame(shown);
            busy += started.elapsed();
        }
        wait();
        (drawing.elapsed() / FRAMES, busy / FRAMES)
    }
}
