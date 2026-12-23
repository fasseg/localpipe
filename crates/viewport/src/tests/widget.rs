//! The viewer as a part of a page of iced, used and drawn without a window.

use std::thread;
use std::time::{Duration, Instant};

use iced::advanced::clipboard;
use iced::advanced::mouse::{self, Cursor, Interaction, ScrollDelta};
use iced::advanced::renderer::{Headless, Style};
use iced::futures::executor::block_on;
use iced::widget::{column, container, row, scrollable, space};
use iced::{
    Color, Element, Event, Fill, Font, Pixels, Point, Renderer, Size, Theme, keyboard, window,
};
use iced_test::runtime::UserInterface;
use iced_test::runtime::user_interface::{Cache, State};
use image::{Rgba, RgbaImage};

use super::plain_ball;
use crate::{Camera, Model, Shading, Side, View, picture, viewport};

/// A page reports the cameras that its viewers ask for.
type Page<'a> = Element<'a, Camera>;

pub const BACKGROUND: [u8; 3] = [0x13, 0x13, 0x13];

/// A window that does not exist: a page of a certain size, and what draws it.
pub struct Stage {
    renderer: Renderer,
    cache: Cache,
    pub size: Size,
    scale: f32,
}

/// With the renderer for graphics cards (`wgpu`) or the one that needs none (`tiny-skia`).
pub fn stage(backend: &str, size: (f32, f32), scale: f32) -> Option<Stage> {
    let new = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some(backend));
    let Some(renderer) = block_on(new) else {
        eprintln!("skipped: no {backend} renderer for the interface");
        return None;
    };
    Some(Stage { renderer, cache: Cache::default(), size: size.into(), scale })
}

impl Stage {
    /// Hands events to the page. Returns the cameras the viewers ask for and the mouse
    /// cursor they want to be shown.
    pub fn send<Message>(
        &mut self,
        page: Element<'_, Message>,
        events: &[Event],
        cursor: Point,
    ) -> (Vec<Message>, Interaction) {
        let (messages, interaction, _) =
            self.update(page, events, Cursor::Available(cursor), false);
        (messages, interaction)
    }

    /// Draws a frame. Returns the picture, and whether the page asks for another frame.
    pub fn frame<Message>(&mut self, page: Element<'_, Message>) -> (RgbaImage, bool) {
        let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
        let (_, _, again) = self.update(page, &[redraw], Cursor::Unavailable, true);
        let (width, height) = (self.size.width * self.scale, self.size.height * self.scale);
        let pixels = Size::new(width.round() as u32, height.round() as u32);
        let [r, g, b] = BACKGROUND;
        let bytes = self.renderer.screenshot(pixels, self.scale, Color::from_rgb8(r, g, b));
        (RgbaImage::from_raw(pixels.width, pixels.height, bytes).unwrap(), again)
    }

    fn update<Message>(
        &mut self,
        page: Element<'_, Message>,
        events: &[Event],
        cursor: Cursor,
        draw: bool,
    ) -> (Vec<Message>, Interaction, bool) {
        let cache = std::mem::take(&mut self.cache);
        let mut interface = UserInterface::build(page, self.size, cache, &mut self.renderer);
        let mut messages = Vec::new();
        let (state, _) = interface.update(
            events,
            cursor,
            &mut self.renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        let (interaction, again) = match state {
            State::Updated { mouse_interaction, redraw_request, .. } => {
                (mouse_interaction, redraw_request != window::RedrawRequest::Wait)
            }
            State::Outdated => (Interaction::None, true),
        };
        if draw {
            let style = Style { text_color: Color::WHITE };
            interface.draw(&mut self.renderer, &Theme::Dark, &style, cursor);
        }
        self.cache = interface.into_cache();
        (messages, interaction, again)
    }

    /// Draws frames until the page is content, as a window does. Models reach the graphics
    /// card on a thread of their own, so the first frames come without them.
    pub fn settled<'a, Message: 'a>(
        &mut self,
        page: impl Fn() -> Element<'a, Message>,
    ) -> RgbaImage {
        for _ in 0..1000 {
            let (picture, again) = self.frame(page());
            if !again {
                return picture;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the page never stopped asking for frames");
    }
}

fn unlit() -> View {
    View { shading: Shading::Colour, grid: false, ..View::default() }
}

fn front() -> Camera {
    Camera::default().looking_from(Side::Front)
}

fn viewer<'a>(model: &Model, camera: Camera) -> Page<'a> {
    viewport(model, camera, unlit(), |camera| camera)
}

fn background(pixel: &Rgba<u8>) -> bool {
    pixel.0[..3] == BACKGROUND
}

/// The smallest rectangle around everything that is not background: left, top, right, bottom.
fn extent(picture: &RgbaImage) -> [u32; 4] {
    let shown = picture.enumerate_pixels().filter(|(_, _, pixel)| !background(pixel));
    shown.fold([u32::MAX, u32::MAX, 0, 0], |[left, top, right, bottom], (x, y, _)| {
        [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
    })
}

/// What `picture` renders, laid over the background of the pages here.
fn expected(model: &Model, camera: Camera, size: (u32, u32)) -> RgbaImage {
    let mut picture = picture(model, camera, unlit(), size).expect("a renderer was found before");
    for pixel in picture.pixels_mut() {
        let cover = u32::from(pixel.0[3]);
        let channel = |at: usize| {
            (u32::from(pixel.0[at]) * cover + u32::from(BACKGROUND[at]) * (255 - cover) + 127) / 255
        };
        *pixel = Rgba([channel(0) as u8, channel(1) as u8, channel(2) as u8, 255]);
    }
    picture
}

/// Compares a part of a page with a part of the same size of a picture. Returns the share
/// of pixels that differ visibly. Pictures are smoothed more than viewers, so some pixels
/// on the borders of shapes always do; a ball of another size, colour or place differs in
/// many times more.
fn differing(
    page: &RgbaImage,
    at: (u32, u32),
    wanted: &RgbaImage,
    from: (u32, u32),
    size: (u32, u32),
) -> f32 {
    let mut wrong = 0;
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (shown, wanted) =
                (page.get_pixel(at.0 + x, at.1 + y), wanted.get_pixel(from.0 + x, from.1 + y));
            wrong +=
                u32::from((0..3).any(|channel| shown.0[channel].abs_diff(wanted.0[channel]) > 24));
        }
    }
    wrong as f32 / (size.0 * size.1) as f32
}

#[test]
fn the_viewer_shows_what_a_picture_shows() {
    let Some(mut stage) = stage("wgpu", (320.0, 240.0), 1.0) else { return };
    let model = plain_ball([0.8, 0.3, 0.1], 0.0, 0.5);
    // The first frame comes at once, before the model is on the graphics card: empty.
    let (first, again) = stage.frame(viewer(&model, front()));
    assert!(again && first.pixels().all(background));

    let page = stage.settled(|| viewer(&model, front()));
    assert_eq!(page.dimensions(), (320, 240));
    // The same colours as in a picture file: the ball is orange, not paler or darker.
    assert_eq!(page.get_pixel(160, 120).0, [231, 149, 89, 255]);
    let wanted = expected(&model, front(), (320, 240));
    let mismatch = differing(&page, (0, 0), &wanted, (0, 0), (320, 240));
    assert!(mismatch < 0.008, "{mismatch}");
    // Once the model is there, the page is drawn only when something changes.
    assert!(!stage.frame(viewer(&model, front())).1);

    // The next frame shows the camera it is given.
    let further = stage.settled(|| viewer(&model, front().zoomed(-3.0)));
    let ([left, top, right, bottom], [_, before, _, _]) = (extent(&further), extent(&page));
    assert!(
        left > 70 && right < 250 && top > before + 20 && bottom < 220,
        "{:?}",
        extent(&further)
    );
}

#[test]
fn the_viewer_is_sharp_and_in_place_on_a_scaled_screen() {
    let Some(mut stage) = stage("wgpu", (320.0, 240.0), 1.5) else { return };
    let model = plain_ball([0.2, 0.5, 0.9], 0.0, 0.5);
    // In the right half of the page, below a strip that stays empty.
    let page = || -> Page<'_> {
        column![space().height(40), row![space().width(160), viewer(&model, front())]].into()
    };
    let shown = stage.settled(page);
    assert_eq!(shown.dimensions(), (480, 360));
    // The viewer is 160 by 200 units, which are 240 by 300 pixels from (240, 60) on, and the
    // ball fills its width up to the margin.
    let [left, top, right, bottom] = extent(&shown);
    let across = (240.0 / 1.06_f32).round() as u32;
    let (wanted_left, wanted_top) = (240 + (240 - across) / 2, 60 + (300 - across) / 2);
    for (found, wanted) in [
        (left, wanted_left),
        (top, wanted_top),
        (right, wanted_left + across),
        (bottom, wanted_top + across),
    ] {
        assert!(found.abs_diff(wanted) <= 2, "{:?}", extent(&shown));
    }
    // Every pixel of the screen is one of the picture: nothing is stretched or blurred.
    let wanted = expected(&model, front(), (240, 300));
    let mismatch = differing(&shown, (240, 60), &wanted, (0, 0), (240, 300));
    assert!(mismatch < 0.008, "{mismatch}");

    // A window that changes its size gets a picture of the new size.
    stage.size = Size::new(400.0, 200.0);
    let shown = stage.settled(page);
    assert_eq!(shown.dimensions(), (600, 300));
    let wanted = expected(&model, front(), (360, 240));
    let resized = differing(&shown, (240, 60), &wanted, (0, 0), (360, 240));
    assert!(resized < 0.008, "{resized}");
}

#[test]
fn a_scrollable_cuts_the_viewer_off_where_it_ends() {
    let model = plain_ball([0.9, 0.8, 0.1], 0.0, 0.5);
    for (scale, at_the_end) in [(1.0, false), (1.5, true)] {
        let Some(mut stage) = stage("wgpu", (300.0, 260.0), scale) else { return };
        // The list is 120 units high and holds 230: a strip of 30, then the viewer of 200.
        let page = || -> Page<'_> {
            let content =
                column![space().height(30), container(viewer(&model, front())).height(200)];
            let list = scrollable(content).width(Fill).height(120);
            let list = if at_the_end { list.anchor_bottom() } else { list };
            column![space().height(40), list].into()
        };
        let shown = stage.settled(page);
        let pixels = |units: u32| (units as f32 * scale).round() as u32;
        // The ball is cut where the list ends, although the viewer goes on past it: at
        // the lower end of the list, or at the upper one once the list is at its end.
        let without_bar =
            image::imageops::crop_imm(&shown, 0, 0, pixels(280), shown.height()).to_image();
        let [_, top, _, bottom] = extent(&without_bar);
        let first_row = if at_the_end { 40 } else { 70 };
        if at_the_end {
            assert!(top == pixels(40) && bottom < pixels(158), "{top} to {bottom} at {scale}");
        } else {
            assert!(top > pixels(72) && bottom == pixels(160), "{top} to {bottom} at {scale}");
        }

        // What is seen is the matching part of the whole picture, not a squeezed one. The
        // bar of the list on the right is left out.
        let wanted = expected(&model, front(), (pixels(300), pixels(200)));
        let (from, rows) = if at_the_end { (80, 120) } else { (0, 90) };
        let size = (pixels(280), pixels(rows));
        let mismatch = differing(&shown, (0, pixels(first_row)), &wanted, (0, pixels(from)), size);
        assert!(mismatch < 0.008, "at {scale}: {mismatch}");
    }
}

#[test]
fn every_viewer_of_a_page_shows_its_own_model() {
    let Some(mut stage) = stage("wgpu", (480.0, 160.0), 1.0) else { return };
    let (red, blue) =
        (plain_ball([0.9, 0.1, 0.1], 0.0, 0.5), plain_ball([0.1, 0.1, 0.9], 0.0, 0.5));
    let page = |last: &Model| -> Page<'_> {
        row![viewer(&red, front()), viewer(&blue, front()), viewer(last, front().zoomed(-3.0))]
            .into()
    };
    let shown = stage.settled(|| page(&red));
    let is = |x: u32, colour: [u8; 3]| {
        let pixel = shown.get_pixel(x, 80);
        (0..3).all(|channel| pixel.0[channel].abs_diff(colour[channel]) < 3)
    };
    assert!(
        is(80, [243, 89, 89]) && is(240, [89, 89, 243]) && is(400, [243, 89, 89]),
        "{:?}",
        shown.get_pixel(80, 80)
    );
    // The third viewer shows the red ball too, but smaller.
    let reds =
        |from: u32| (from..from + 160).filter(|x| !background(shown.get_pixel(*x, 80))).count();
    assert!(reds(320) + 40 < reds(0), "{} and {}", reds(320), reds(0));

    // It gets another model: the other viewers stay as they are.
    let shown = stage.settled(|| page(&blue));
    assert_eq!(shown.get_pixel(400, 80).0[2], 243);
    assert_eq!(shown.get_pixel(80, 80).0[0], 243);
}

#[test]
fn without_a_graphics_card_the_viewer_stays_empty() {
    let Some(mut stage) = stage("tiny-skia", (200.0, 150.0), 1.0) else { return };
    let model = plain_ball([0.9, 0.1, 0.1], 0.0, 0.5);
    let shown = stage.settled(|| viewer(&model, front()));
    assert!(shown.pixels().all(background));
    // The mouse still works, and nothing asks for frames for ever.
    let wheel =
        Event::Mouse(mouse::Event::WheelScrolled { delta: ScrollDelta::Lines { x: 0.0, y: 1.0 } });
    let (cameras, _) = stage.send(viewer(&model, front()), &[wheel], Point::new(100.0, 75.0));
    assert_eq!(cameras.len(), 1);
    assert!(!stage.frame(viewer(&model, front())).1);
}

pub fn pressed(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(button))
}

pub fn released(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(button))
}

pub fn moved(to: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position: to })
}

/// The viewer in the left 200 units of a page of 400 by 300, the way an application uses it:
/// the camera it reports last is the one it is given next.
struct Desk {
    stage: Stage,
    model: Model,
    camera: Camera,
    view: View,
}

impl Desk {
    fn new() -> Option<Self> {
        let stage = stage("tiny-skia", (400.0, 300.0), 1.0)?;
        let model = plain_ball([0.9, 0.1, 0.1], 0.0, 0.5);
        Some(Self { stage, model, camera: Camera::default(), view: View::default() })
    }

    fn page(&self) -> Page<'static> {
        let viewer = viewport(&self.model, self.camera, self.view, |camera| camera);
        row![container(viewer).width(200), space().width(200)].into()
    }

    /// Returns how many cameras were reported, and the mouse cursor.
    fn send(&mut self, event: Event, cursor: (f32, f32)) -> (usize, Interaction) {
        let (cameras, interaction) = self.stage.send(self.page(), &[event], cursor.into());
        if let Some(last) = cameras.last() {
            self.camera = *last;
        }
        let _ = self.stage.frame(self.page());
        (cameras.len(), interaction)
    }
}

#[test]
fn dragging_turns_the_model_and_goes_on_outside_the_viewer() {
    let Some(mut desk) = Desk::new() else { return };
    let start = desk.camera;
    assert_eq!(desk.send(moved(Point::new(100.0, 150.0)), (100.0, 150.0)), (0, Interaction::Grab));
    assert_eq!(desk.send(moved(Point::new(300.0, 150.0)), (300.0, 150.0)), (0, Interaction::None));

    assert_eq!(desk.send(pressed(mouse::Button::Left), (100.0, 150.0)), (0, Interaction::Grabbing));
    assert_eq!(
        desk.send(moved(Point::new(150.0, 150.0)), (150.0, 150.0)),
        (1, Interaction::Grabbing)
    );
    let inside = desk.camera;
    assert!(
        inside.yaw != start.yaw && inside.pitch == start.pitch && inside.distance == start.distance
    );
    // Over the rest of the page, and past the border of the window.
    assert_eq!(
        desk.send(moved(Point::new(350.0, 150.0)), (350.0, 150.0)),
        (1, Interaction::Grabbing)
    );
    assert_eq!(
        desk.send(moved(Point::new(500.0, -40.0)), (500.0, -40.0)),
        (1, Interaction::Grabbing)
    );
    let outside = desk.camera;
    assert!((outside.yaw - start.yaw).abs() > 3.0 * (inside.yaw - start.yaw).abs());
    assert!(outside.pitch != start.pitch);
    // The way back with the mouse is the way back with the camera.
    assert_eq!(
        desk.send(moved(Point::new(100.0, 150.0)), (100.0, 150.0)),
        (1, Interaction::Grabbing)
    );
    assert_eq!(desk.camera, start);

    desk.send(moved(Point::new(300.0, 100.0)), (300.0, 100.0));
    let dropped = desk.camera;
    assert_eq!(desk.send(released(mouse::Button::Left), (300.0, 100.0)), (0, Interaction::None));
    assert_eq!(desk.send(moved(Point::new(100.0, 100.0)), (100.0, 100.0)), (0, Interaction::Grab));
    assert_eq!(desk.camera, dropped);
    // A press outside is none of the viewer's business.
    assert_eq!(desk.send(pressed(mouse::Button::Left), (300.0, 100.0)), (0, Interaction::None));
    assert_eq!(desk.send(moved(Point::new(100.0, 100.0)), (100.0, 100.0)), (0, Interaction::Grab));
}

#[test]
fn other_buttons_and_shift_move_the_model() {
    let Some(mut desk) = Desk::new() else { return };
    let start = desk.camera;
    for button in [mouse::Button::Right, mouse::Button::Middle] {
        desk.camera = start;
        assert_eq!(desk.send(pressed(button), (100.0, 150.0)), (0, Interaction::Move));
        assert_eq!(
            desk.send(moved(Point::new(130.0, 170.0)), (130.0, 170.0)),
            (1, Interaction::Move)
        );
        assert!(desk.camera.offset != start.offset && desk.camera.yaw == start.yaw);
        // Letting go of another button does not end it.
        desk.send(released(mouse::Button::Left), (130.0, 170.0));
        assert_eq!(
            desk.send(moved(Point::new(140.0, 170.0)), (140.0, 170.0)),
            (1, Interaction::Move)
        );
        assert_eq!(desk.send(released(button), (140.0, 170.0)), (0, Interaction::Grab));
    }

    desk.camera = start;
    let shift = |held: bool| {
        let modifiers =
            if held { keyboard::Modifiers::SHIFT } else { keyboard::Modifiers::empty() };
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))
    };
    desk.send(shift(true), (100.0, 150.0));
    assert_eq!(desk.send(pressed(mouse::Button::Left), (100.0, 150.0)), (0, Interaction::Move));
    assert_eq!(desk.send(moved(Point::new(90.0, 150.0)), (90.0, 150.0)), (1, Interaction::Move));
    assert!(desk.camera.offset != start.offset && desk.camera.yaw == start.yaw);
    desk.send(released(mouse::Button::Left), (90.0, 150.0));
    desk.send(shift(false), (90.0, 150.0));
    desk.send(pressed(mouse::Button::Left), (90.0, 150.0));
    assert_eq!(
        desk.send(moved(Point::new(80.0, 150.0)), (80.0, 150.0)),
        (1, Interaction::Grabbing)
    );

    // A window that loses the keyboard never hears of the button being let go.
    assert_eq!(
        desk.send(Event::Window(window::Event::Unfocused), (80.0, 150.0)),
        (0, Interaction::Grab)
    );
    assert_eq!(desk.send(moved(Point::new(60.0, 150.0)), (60.0, 150.0)), (0, Interaction::Grab));
}

#[test]
fn the_wheel_zooms_and_a_double_click_fits() {
    let Some(mut desk) = Desk::new() else { return };
    let start = desk.camera;
    let wheel = |y: f32| {
        Event::Mouse(mouse::Event::WheelScrolled { delta: ScrollDelta::Lines { x: 0.0, y } })
    };
    assert_eq!(desk.send(wheel(1.0), (300.0, 150.0)).0, 0);
    assert_eq!(desk.send(wheel(1.0), (100.0, 150.0)).0, 1);
    let once = desk.camera;
    assert!(once.distance < start.distance && once.offset == start.offset);
    // Away from the middle, the point under the cursor stays where it is: the model moves.
    desk.send(wheel(1.0), (40.0, 60.0));
    assert!(desk.camera.distance < once.distance && desk.camera.offset != start.offset);
    // Touchpads report pixels.
    let before = desk.camera;
    let pixels = Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Pixels { x: 0.0, y: -25.0 },
    });
    desk.send(pixels, (100.0, 150.0));
    assert!(desk.camera.distance > before.distance);

    // Turns of the wheel that arrive before the application answers add up, and no wheel
    // gets the model out of reach.
    desk.camera = start;
    let page = desk.page();
    let (cameras, _) = desk.stage.send(page, &[wheel(1.0), wheel(1.0)], Point::new(100.0, 150.0));
    assert_eq!(cameras.len(), 2);
    assert!(cameras[1].distance < cameras[0].distance && cameras[0] == once);
    let page = desk.page();
    let (cameras, _) =
        desk.stage.send(page, &[wheel(-1e9), wheel(-1e9), wheel(-1e9)], Point::new(100.0, 150.0));
    assert_eq!(cameras.len(), 1);
    assert!(cameras[0].distance.is_finite());

    // The camera belongs to the application. If it does not take what the viewer asked
    // for, the viewer goes on from the camera it is given.
    desk.camera = start;
    let _ = desk.stage.frame(desk.page());
    let page = desk.page();
    let (again, _) = desk.stage.send(page, &[wheel(1.0)], Point::new(100.0, 150.0));
    assert_eq!(again, [once]);

    desk.camera = once.turned(iced::Vector::new(40.0, 10.0));
    desk.send(wheel(2.0), (30.0, 40.0));
    let somewhere = desk.camera;
    desk.send(pressed(mouse::Button::Left), (100.0, 150.0));
    desk.send(released(mouse::Button::Left), (100.0, 150.0));
    assert_eq!(desk.camera, somewhere);
    assert_eq!(desk.send(pressed(mouse::Button::Left), (100.0, 150.0)), (1, Interaction::Grab));
    assert_eq!(desk.camera, somewhere.fitted());
    assert!(desk.camera.distance == 1.0 && desk.camera.yaw == somewhere.yaw);
}

#[test]
fn the_flat_view_is_moved_and_zoomed_on_its_own() {
    let Some(mut desk) = Desk::new() else { return };
    desk.view.shading = Shading::Uv;
    let start = desk.camera;
    assert_eq!(desk.send(pressed(mouse::Button::Left), (100.0, 150.0)), (0, Interaction::Grabbing));
    assert_eq!(desk.send(moved(Point::new(120.0, 140.0)), (120.0, 140.0)).0, 1);
    assert!(desk.camera.flat != start.flat);
    let wheel =
        Event::Mouse(mouse::Event::WheelScrolled { delta: ScrollDelta::Lines { x: 0.0, y: 1.0 } });
    desk.send(wheel, (60.0, 60.0));
    // The view in space is still where it was.
    let Camera { yaw, pitch, offset, .. } = desk.camera;
    assert_eq!((yaw, pitch, offset), (start.yaw, start.pitch, start.offset));
}
