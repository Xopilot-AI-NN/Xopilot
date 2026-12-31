//! Optional GTK 3 desktop pet for a Wayland layer-shell compositor.
//! Include this module under `cfg(all(target_os = "linux", feature = "desktop"))`.
//! All calls, including dropping the handle, belong on the initialized GTK thread.

use gtk::{cairo, gdk, gdk_pixbuf, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    ffi::{c_char, c_int},
    rc::Rc,
    sync::OnceLock,
};

pub use gdk_pixbuf::Pixbuf;

/// Clips sampled at 24 fps. Repeat frames here to preserve slower source rates.
/// Empty clips borrow frames from the first nonempty clip in idle/walk/sleep order.
#[derive(Default)]
pub struct Animation {
    pub idle: Vec<Pixbuf>,
    pub walk: Vec<Pixbuf>,
    pub sleep: Vec<Pixbuf>,
}

impl Animation {
    fn clip(&self, phase: Phase) -> &[Pixbuf] {
        let preferred = match phase {
            Phase::Idle => &self.idle,
            Phase::Walk | Phase::Dance => &self.walk,
            Phase::Sleep => &self.sleep,
        };
        [preferred, &self.idle, &self.walk, &self.sleep]
            .into_iter()
            .find(|clip| !clip.is_empty())
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    GtkThreadRequired,
    NotWayland,
    LayerShellLibrary,
    LayerShellProtocol,
    NoMonitor,
    NoRgbaVisual,
}

/// Check the actual GTK backend and the compositor, not session variables.
/// The first protocol check can do a Wayland roundtrip.
pub fn available() -> Result<(), Unavailable> {
    backend().map(|_| ())
}

/// Top-left position and sprite size, in logical pixels relative to the
/// selected monitor. The input region includes transparent pixels inside
/// this rectangle. Frames are scaled to fit the rectangle.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            x: 24,
            y: 24,
            width: 96,
            height: 96,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetEvent {
    Click,
    Interact,
    DragEnded { x: i32, y: i32 },
}

/// Decode a local PNG before handing it to the overlay.
pub fn png_frame(
    bytes: &[u8],
) -> Result<Pixbuf, glib::Error> {
    let loader =
        gdk_pixbuf::PixbufLoader::with_type("png")?;
    if let Err(error) = loader.write(bytes) {
        let _ = loader.close();
        return Err(error);
    }
    loader.close()?;
    loader.pixbuf().ok_or_else(|| {
        glib::Error::new(
            gdk_pixbuf::PixbufError::CorruptImage,
            "PNG has no frame",
        )
    })
}

pub struct DesktopPet {
    window: gtk::Window,
    state: Rc<RefCell<State>>,
    running: Rc<Cell<bool>>,
    tick: Option<gtk::TickCallbackId>,
}

impl DesktopPet {
    /// Map an overlay-layer surface on `monitor`; never create a regular
    /// toplevel as a fallback. The caller can keep its in-app pet on error.
    /// An empty frame list is invisible and takes no input.
    pub fn start(
        monitor: &gdk::Monitor,
        placement: Placement,
        frames: Vec<Pixbuf>,
        on_event: impl Fn(PetEvent) + 'static,
    ) -> Result<Self, Unavailable> {
        Self::start_with(
            monitor,
            placement,
            Playback::Loop(frames),
            on_event,
        )
    }

    /// Start at `placement.x` on the monitor's bottom edge (`placement.y` is
    /// ignored). A click wakes a sleeper or briefly stops an awake pet. Drag
    /// anywhere on the output; after resting it walks back to the bottom.
    /// With every clip empty, the surface is invisible and takes no input.
    pub fn start_animated(
        monitor: &gdk::Monitor,
        mut placement: Placement,
        animation: Animation,
        on_event: impl Fn(PetEvent) + 'static,
    ) -> Result<Self, Unavailable> {
        placement.y = i32::MAX;
        Self::start_with(
            monitor,
            placement,
            Playback::Animated(
                animation,
                Motion::default(),
            ),
            on_event,
        )
    }

    fn start_with(
        monitor: &gdk::Monitor,
        placement: Placement,
        playback: Playback,
        on_event: impl Fn(PetEvent) + 'static,
    ) -> Result<Self, Unavailable> {
        let (display, shell) = backend()?;
        if !(0..display.n_monitors()).any(|i| {
            display.monitor(i).as_ref() == Some(monitor)
        }) {
            return Err(Unavailable::NoMonitor);
        }
        let visual = display
            .default_screen()
            .rgba_visual()
            .ok_or(Unavailable::NoRgbaVisual)?;
        let window =
            gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_decorated(false);
        window.set_accept_focus(false);
        window.set_visual(Some(&visual));
        window.set_app_paintable(true);
        shell.configure(&window, monitor);
        // Store an empty region even before realization, so no frame of the
        // transparent surface is ever mapped with a default full input region.
        window.input_shape_combine_region(Some(
            &cairo::Region::create(),
        ));
        window.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::POINTER_MOTION_MASK,
        );

        let state = Rc::new(RefCell::new(State {
            placement,
            bounds: (0, 0),
            playback: Playback::Loop(Vec::new()),
            elapsed: 0,
            drag: None,
        }));
        let running = Rc::new(Cell::new(true));
        let weak = window.downgrade();
        let invalidated =
            monitor.connect_invalidate(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.close();
                }
            });
        window.connect_destroy({
            let monitor = monitor.clone();
            let running = running.clone();
            let invalidated = Cell::new(Some(invalidated));
            let state = state.clone();
            move |_| {
                running.set(false);
                state.borrow_mut().playback =
                    Playback::Loop(Vec::new());
                if let Some(id) = invalidated.take() {
                    monitor.disconnect(id);
                }
            }
        });
        connect_surface(&window, &state, on_event);

        let mut pet = Self {
            window,
            state,
            running,
            tick: None,
        };
        pet.set_playback(playback);
        pet.window.show();
        Ok(pet)
    }

    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    pub fn dance(&self) {
        if let Playback::Animated(_, motion) =
            &mut self.state.borrow_mut().playback
        {
            motion.enter(Phase::Dance);
        }
    }

    pub fn set_sleeping(&self, sleep: bool) {
        if !self.is_running() {
            return;
        }
        let mut state = self.state.borrow_mut();
        if let Playback::Animated(_, motion) =
            &mut state.playback
        {
            motion.walked = false;
            motion.enter(if sleep {
                Phase::Sleep
            } else {
                Phase::Walk
            });
        }
        damage(&self.window, state.rect());
    }

    /// Drop also stops the overlay. Calling stop more than once is safe.
    pub fn stop(&mut self) {
        if self.running.replace(false) {
            self.remove_tick();
            // SAFETY: this is our window; after destruction the running flag
            // prevents all further widget access through this handle.
            unsafe { self.window.destroy() };
        }
    }

    /// Publish one frame from an external producer; GTK schedules its paint.
    pub fn set_frame(&mut self, frame: Pixbuf) {
        self.set_frames(vec![frame]);
    }

    /// Loop at 24 source frames/s, sampled by the GTK frame clock at the
    /// compositor's refresh cadence (e.g. 60 Hz). Late callbacks skip frames;
    /// only a changed source frame requests a repaint. Replaces autonomous
    /// behavior if started with `start_animated`.
    pub fn set_frames(&mut self, frames: Vec<Pixbuf>) {
        self.set_playback(Playback::Loop(frames));
    }

    fn set_playback(&mut self, playback: Playback) {
        if !self.is_running() {
            return;
        }
        self.remove_tick();
        let (before, after, ticking) = {
            let mut state = self.state.borrow_mut();
            let before = state.rect();
            state.playback = playback;
            state.elapsed = 0;
            if state.frame().is_none() {
                state.drag = None;
            }
            let ticking = match &state.playback {
                Playback::Loop(frames) => frames.len() > 1,
                Playback::Animated(..) => {
                    state.frame().is_some()
                }
            };
            (before, state.rect(), ticking)
        };
        update_surface(&self.window, before, after);
        if ticking {
            let state = self.state.clone();
            let last = Cell::new(None);
            self.tick =
                Some(self.window.add_tick_callback(
                    move |window, clock| {
                        let time = clock.frame_time();
                        let dt = time
                            .saturating_sub(
                                last.replace(Some(time))
                                    .unwrap_or(time),
                            )
                            .max(0);
                        let (before, after, repaint) = {
                            let mut state =
                                state.borrow_mut();
                            let before = state.rect();
                            let frame = state
                                .frame()
                                .map(Pixbuf::as_ptr);
                            let flipped = state.flipped();
                            state.advance(dt);
                            let repaint = frame
                                != state
                                    .frame()
                                    .map(Pixbuf::as_ptr)
                                || flipped
                                    != state.flipped();
                            (before, state.rect(), repaint)
                        };
                        if before != after || repaint {
                            update_surface(
                                window, before, after,
                            );
                        }
                        glib::ControlFlow::Continue
                    },
                ));
        }
    }

    fn remove_tick(&mut self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }
}

impl Drop for DesktopPet {
    fn drop(&mut self) {
        self.stop();
    }
}

fn frame_index(elapsed_us: i64, count: usize) -> usize {
    ((i128::from(elapsed_us.max(0)) * 24 / 1_000_000)
        % count as i128) as usize
}

type Rect = (i32, i32, i32, i32);

enum Playback {
    Loop(Vec<Pixbuf>),
    Animated(Animation, Motion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Walk,
    Dance,
    Sleep,
}

struct Motion {
    phase: Phase,
    age: i64,
    walked: bool,
    direction: f64,
    // Keep fractions between refreshes; drawing and input share the rounded rect.
    position: Option<(f64, f64)>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            age: 0,
            walked: false,
            direction: 1.,
            position: None,
        }
    }
}

impl Motion {
    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.age = 0;
        self.position = None;
    }

    fn rest(&mut self) {
        self.walked = false;
        self.enter(Phase::Idle);
    }

    fn activate(&mut self) {
        if self.phase == Phase::Sleep {
            self.walked = false;
            self.enter(Phase::Walk);
        } else {
            self.rest();
        }
    }

    fn advance(
        &mut self,
        dt: i64,
        placement: &mut Placement,
        bounds: (i32, i32),
    ) {
        if bounds.0 <= 0 || bounds.1 <= 0 {
            return;
        }
        self.age = self.age.saturating_add(dt);
        match self.phase {
            Phase::Idle if self.age >= 2_200_000 => {
                self.enter(if self.walked {
                    Phase::Sleep
                } else {
                    Phase::Walk
                });
            }
            Phase::Sleep if self.age >= 5_400_000 => {
                self.activate()
            }
            Phase::Dance if self.age >= 4_000_000 => {
                self.rest()
            }
            Phase::Walk => {
                let (x, y, w, h) =
                    bounded_rect(*placement, bounds)
                        .unwrap();
                let max_x = f64::from(bounds.0 - w);
                let bottom = f64::from(bounds.1 - h);
                let (mut x, mut y) =
                    self.position.unwrap_or((
                        f64::from(x),
                        f64::from(y),
                    ));
                // Limit the distance after a stalled main loop or compositor.
                let seconds =
                    dt.min(50_000) as f64 / 1_000_000.;
                if y < bottom {
                    y = (y + 320. * seconds).min(bottom);
                    if y == bottom {
                        // Returning after a drag doesn't spend the stroll budget.
                        self.age = 0;
                    }
                } else if max_x > 0. {
                    x += self.direction * 56. * seconds;
                    if x <= 0. || x >= max_x {
                        self.direction =
                            if x <= 0. { 1. } else { -1. };
                    }
                }
                x = x.clamp(0., max_x);
                self.position = Some((x, y));
                placement.x = x.round() as i32;
                placement.y = if y >= bottom {
                    i32::MAX
                } else {
                    y.round() as i32
                };
                if y >= bottom && self.age >= 3_600_000 {
                    self.walked = true;
                    self.enter(Phase::Idle);
                }
            }
            _ => {}
        }
    }
}

struct State {
    placement: Placement,
    bounds: (i32, i32),
    playback: Playback,
    elapsed: i64,
    drag: Option<Drag>,
}

struct Drag {
    press: (f64, f64),
    origin: (i32, i32),
    moved: bool,
}

impl State {
    fn frame(&self) -> Option<&Pixbuf> {
        let (frames, elapsed) = match &self.playback {
            Playback::Loop(frames) => {
                (frames.as_slice(), self.elapsed)
            }
            Playback::Animated(animation, motion) => {
                (animation.clip(motion.phase), motion.age)
            }
        };
        if frames.is_empty() {
            return None;
        }
        frames.get(frame_index(elapsed, frames.len()))
    }

    fn rect(&self) -> Option<Rect> {
        self.frame()?;
        let (x, mut y, w, h) =
            bounded_rect(self.placement, self.bounds)?;
        if let Playback::Animated(_, motion) =
            &self.playback
            && motion.phase == Phase::Dance
        {
            let beat = std::f64::consts::PI
                * motion.age as f64
                / 500_000.;
            y = (y
                - (beat.sin().abs() * f64::from(h) * 0.22)
                    .round() as i32)
                .max(0);
        }
        Some((x, y, w, h))
    }

    fn flipped(&self) -> bool {
        matches!(&self.playback, Playback::Animated(_, motion) if motion.direction < 0.)
    }

    fn advance(&mut self, dt: i64) {
        match &mut self.playback {
            Playback::Loop(_) => {
                self.elapsed =
                    self.elapsed.saturating_add(dt)
            }
            Playback::Animated(_, motion)
                if self.drag.is_none() =>
            {
                motion.advance(
                    dt,
                    &mut self.placement,
                    self.bounds,
                );
            }
            _ => {}
        }
    }

    fn activate(&mut self) {
        if let Playback::Animated(_, motion) =
            &mut self.playback
        {
            motion.activate();
        }
    }

    fn move_drag(&mut self, (x, y): (f64, f64)) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let (dx, dy) = (x - drag.press.0, y - drag.press.1);
        if !drag.moved && dx.abs().max(dy.abs()) >= 4.0 {
            drag.moved = true;
            if let Playback::Animated(_, motion) =
                &mut self.playback
            {
                motion.rest();
            }
        }
        if drag.moved {
            let mut placement = self.placement;
            placement.x = (f64::from(drag.origin.0) + dx)
                .round() as i32;
            placement.y = (f64::from(drag.origin.1) + dy)
                .round() as i32;
            if let Some((x, y, _, _)) =
                bounded_rect(placement, self.bounds)
            {
                self.placement.x = x;
                self.placement.y = y;
            }
        }
        true
    }
}

fn bounded_rect(
    p: Placement,
    (width, height): (i32, i32),
) -> Option<Rect> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let w = p.width.clamp(1, width);
    let h = p.height.clamp(1, height);
    Some((
        p.x.clamp(0, width - w),
        p.y.clamp(0, height - h),
        w,
        h,
    ))
}

fn damage(window: &gtk::Window, rect: Option<Rect>) {
    if let Some((x, y, w, h)) = rect {
        window.queue_draw_area(x, y, w, h);
    }
}

fn update_surface(
    window: &gtk::Window,
    before: Option<Rect>,
    after: Option<Rect>,
) {
    if before != after {
        let region = match after {
            Some((x, y, w, h)) => {
                cairo::Region::create_rectangle(
                    &cairo::RectangleInt::new(x, y, w, h),
                )
            }
            None => cairo::Region::create(),
        };
        window.input_shape_combine_region(Some(&region));
        damage(window, before);
    }
    damage(window, after);
}

fn connect_surface(
    window: &gtk::Window,
    state: &Rc<RefCell<State>>,
    on_event: impl Fn(PetEvent) + 'static,
) {
    window.connect_draw({
        let state = state.clone();
        move |_, cr| {
            cr.set_operator(cairo::Operator::Clear);
            let _ = cr.paint();
            let state = state.borrow();
            if let (Some((x, y, w, h)), Some(frame)) =
                (state.rect(), state.frame())
            {
                cr.set_operator(cairo::Operator::Over);
                cr.translate(x.into(), y.into());
                if state.flipped() {
                    cr.translate(w.into(), 0.);
                    cr.scale(-1., 1.);
                }
                cr.scale(
                    f64::from(w) / f64::from(frame.width()),
                    f64::from(h)
                        / f64::from(frame.height()),
                );
                cr.set_source_pixbuf(frame, 0.0, 0.0);
                let _ = cr.paint();
            }
            glib::Propagation::Stop
        }
    });
    window.connect_size_allocate({
        let state = state.clone();
        move |window, size| {
            let (before, after) = {
                let mut state = state.borrow_mut();
                let before = state.rect();
                let bounds = (size.width(), size.height());
                if state.bounds != bounds {
                    state.bounds = bounds;
                    if let Playback::Animated(_, motion) =
                        &mut state.playback
                    {
                        motion.position = None;
                    }
                }
                (before, state.rect())
            };
            update_surface(window, before, after);
        }
    });
    let on_event = Rc::new(on_event);
    window.connect_button_press_event({
        let on_event = on_event.clone();
        let state = state.clone();
        move |_, event| {
            let mut state = state.borrow_mut();
            if event.button() == 3 || (event.button() == 1 && event.event_type()==gdk::EventType::DoubleButtonPress) {
                drop(state);
                on_event(PetEvent::Interact);
                return glib::Propagation::Stop;
            }
            if event.button() != 1
                || event.event_type()
                    != gdk::EventType::ButtonPress
                || state.drag.is_some()
            {
                return glib::Propagation::Proceed;
            }
            if let Some((x, y, w, h)) = state.rect() {
                let (px, py) = event.position();
                if (f64::from(x)..f64::from(x + w))
                    .contains(&px)
                    && (f64::from(y)..f64::from(y + h))
                        .contains(&py)
                {
                    state.drag = Some(Drag {
                        press: (px, py),
                        origin: (x, y),
                        moved: false,
                    });
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        }
    });
    // The local Wayland implicit pointer grab keeps the release/motion on
    // this fixed surface during a drag, even when the pointer leaves the pet.
    window.connect_motion_notify_event({
        let state = state.clone();
        move |window, event| {
            let (before, after) = {
                let mut state = state.borrow_mut();
                let before = state.rect();
                if !state.move_drag(event.position()) {
                    return glib::Propagation::Proceed;
                }
                (before, state.rect())
            };
            update_surface(window, before, after);
            glib::Propagation::Stop
        }
    });
    window.connect_button_release_event({
        let state = state.clone();
        move |window, event| {
            if event.button() != 1 {
                return glib::Propagation::Proceed;
            }
            let (before, after, result) = {
                let mut state = state.borrow_mut();
                let before = state.rect();
                if !state.move_drag(event.position()) {
                    return glib::Propagation::Proceed;
                }
                let drag = state.drag.take().unwrap();
                let result = if drag.moved {
                    PetEvent::DragEnded {
                        x: state.placement.x,
                        y: state.placement.y,
                    }
                } else {
                    state.activate();
                    PetEvent::Click
                };
                (before, state.rect(), result)
            };
            update_surface(window, before, after);
            on_event(result);
            glib::Propagation::Stop
        }
    });
    window.connect_grab_broken_event({
        let state = state.clone();
        move |_, _| {
            state.borrow_mut().drag = None;
            glib::Propagation::Proceed
        }
    });
    window.connect_unmap({
        let state = state.clone();
        move |_| state.borrow_mut().drag = None
    });
}

fn backend()
-> Result<(gdk::Display, &'static LayerShell), Unavailable>
{
    if !gtk::is_initialized_main_thread() {
        return Err(Unavailable::GtkThreadRequired);
    }
    let display = gdk::Display::default()
        .ok_or(Unavailable::NotWayland)?;
    if display.type_().name() != "GdkWaylandDisplay" {
        return Err(Unavailable::NotWayland);
    }
    static SHELL: OnceLock<Option<LayerShell>> =
        OnceLock::new();
    let shell = SHELL
        .get_or_init(LayerShell::load)
        .as_ref()
        .ok_or(Unavailable::LayerShellLibrary)?;
    // SAFETY: checked all symbols against the GTK 3 layer-shell ABI at load.
    if unsafe { (shell.is_supported)() } == 0 {
        return Err(Unavailable::LayerShellProtocol);
    }
    Ok((display, shell))
}

type WindowPtr = *mut gtk::ffi::GtkWindow;
type SetInt = unsafe extern "C" fn(WindowPtr, c_int);

struct LayerShell {
    // The library installs GTK hooks, so keep it loaded for the process.
    _library: libloading::Library,
    is_supported: unsafe extern "C" fn() -> c_int,
    init: unsafe extern "C" fn(WindowPtr),
    namespace:
        unsafe extern "C" fn(WindowPtr, *const c_char),
    layer: SetInt,
    monitor: unsafe extern "C" fn(
        WindowPtr,
        *mut gdk::ffi::GdkMonitor,
    ),
    anchor: unsafe extern "C" fn(WindowPtr, c_int, c_int),
    exclusive_zone: SetInt,
    respect_close: Option<SetInt>,
}

impl LayerShell {
    fn load() -> Option<Self> {
        // SAFETY: open the GTK 3 soname and bind signatures from gtk-layer-shell.h.
        unsafe {
            let library = libloading::Library::new(
                "libgtk-layer-shell.so.0",
            )
            .ok()?;
            Some(Self {
                is_supported: *library
                    .get(b"gtk_layer_is_supported\0")
                    .ok()?,
                init: *library
                    .get(b"gtk_layer_init_for_window\0")
                    .ok()?,
                namespace: *library
                    .get(b"gtk_layer_set_namespace\0")
                    .ok()?,
                layer: *library
                    .get(b"gtk_layer_set_layer\0")
                    .ok()?,
                monitor: *library
                    .get(b"gtk_layer_set_monitor\0")
                    .ok()?,
                anchor: *library
                    .get(b"gtk_layer_set_anchor\0")
                    .ok()?,
                exclusive_zone: *library
                    .get(b"gtk_layer_set_exclusive_zone\0")
                    .ok()?,
                respect_close: library
                    .get(b"gtk_layer_set_respect_close\0")
                    .ok()
                    .map(|s| *s),
                _library: library,
            })
        }
    }

    fn configure(
        &self,
        window: &gtk::Window,
        monitor: &gdk::Monitor,
    ) {
        // SAFETY: live GTK/GDK pointers; called before realization, after the
        // support check, on the GTK thread. Keyboard interactivity defaults to NONE.
        unsafe {
            let ptr = window.as_ptr();
            (self.init)(ptr);
            (self.namespace)(ptr, c"xopilot-pet".as_ptr());
            (self.layer)(ptr, 3); // GTK_LAYER_SHELL_LAYER_OVERLAY
            (self.monitor)(ptr, monitor.as_ptr());
            for edge in 0..4 {
                (self.anchor)(ptr, edge, 1);
            }
            // Fill the output, including reserved areas, but reserve no space.
            (self.exclusive_zone)(ptr, -1);
            if let Some(set) = self.respect_close {
                set(ptr, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_a_24_fps_loop_by_elapsed_time() {
        assert_eq!(frame_index(41_666, 3), 0);
        assert_eq!(frame_index(41_667, 3), 1);
        assert_eq!(frame_index(100_000, 3), 2);
        assert_eq!(frame_index(125_000, 3), 0);
    }

    #[test]
    fn hitbox_stays_in_logical_monitor_bounds() {
        let p = Placement {
            x: -7,
            y: 140,
            width: 96,
            height: 30,
        };
        assert_eq!(
            bounded_rect(p, (80, 100)),
            Some((0, 70, 80, 30))
        );
        assert_eq!(bounded_rect(p, (0, 100)), None);
    }

    #[test]
    fn motion_walks_rests_sleeps_and_responds_to_clicks() {
        let mut motion = Motion::default();
        let mut p = Placement {
            y: i32::MAX,
            ..Placement::default()
        };
        let bounds = (230, 150);
        motion.advance(2_200_000, &mut p, bounds);
        assert_eq!(motion.phase, Phase::Walk);
        for _ in 0..6 {
            motion.advance(5_000, &mut p, bounds);
        }
        assert_eq!(
            bounded_rect(p, bounds),
            Some((26, 54, 96, 96))
        );
        for _ in 0..71 {
            motion.advance(50_000, &mut p, bounds);
        }
        assert_eq!(motion.direction, -1.);
        assert_eq!(motion.phase, Phase::Walk);
        motion.advance(20_000, &mut p, bounds);
        assert_eq!(motion.phase, Phase::Idle);
        motion.advance(2_200_000, &mut p, bounds);
        assert_eq!(motion.phase, Phase::Sleep);
        motion.activate();
        assert_eq!(motion.phase, Phase::Walk);
        motion.activate();
        assert_eq!(motion.phase, Phase::Idle);
    }

    #[test]
    fn pet_returns_to_bottom_after_a_drop() {
        let mut motion = Motion::default();
        let mut p = Placement {
            y: 1,
            ..Placement::default()
        };
        let bounds = (200, 150);
        motion.advance(2_200_000, &mut p, bounds);
        motion.advance(25_000, &mut p, bounds);
        assert_eq!((p.x, p.y), (24, 9));
        for _ in 0..6 {
            motion.advance(25_000, &mut p, bounds);
        }
        assert_eq!(
            bounded_rect(p, bounds),
            Some((24, 54, 96, 96))
        );
        motion.advance(25_000, &mut p, bounds);
        assert_eq!(
            bounded_rect(p, bounds),
            Some((25, 54, 96, 96))
        );
    }

    #[test]
    fn drag_uses_original_offset_and_clamps_at_edges() {
        let mut state = State {
            placement: Placement::default(),
            bounds: (150, 150),
            playback: Playback::Animated(
                Animation::default(),
                Motion::default(),
            ),
            elapsed: 0,
            drag: Some(Drag {
                press: (30., 30.),
                origin: (24, 24),
                moved: false,
            }),
        };
        assert!(state.rect().is_none()); // All clips empty.
        state.advance(2_200_000);
        let Playback::Animated(_, motion) = &state.playback
        else {
            unreachable!()
        };
        assert_eq!(motion.age, 0); // Holding the pointer pauses motion.
        assert!(state.move_drag((33., 29.)));
        assert!(!state.drag.as_ref().unwrap().moved);
        assert_eq!(
            (state.placement.x, state.placement.y),
            (24, 24)
        );
        assert!(state.move_drag((200., -10.)));
        assert!(state.drag.as_ref().unwrap().moved);
        assert_eq!(
            (state.placement.x, state.placement.y),
            (54, 0)
        );
        assert!(state.move_drag((38., 30.)));
        assert_eq!(
            (state.placement.x, state.placement.y),
            (32, 24)
        );
    }
}
