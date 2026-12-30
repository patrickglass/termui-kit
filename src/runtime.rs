//! An Elm-style runtime. A [`Model`] takes an [`Event`] and records what it
//! wants in a [`Cx`]: effects (work the host carries out), lines for the
//! scrollback, frame requests, and quit. Effects are data, so `update` stays
//! deterministic and a test can read them instead of running them.
//!
//! [`Program`] is the step API. The host feeds it events and time, takes the
//! effects, and asks it to render. It never blocks and never spawns threads,
//! so an async host (such as one on tokio) can drive it
//! from its own loop:
//!
//! 1. `handle(event, now)` for each input, app message, or timer.
//! 2. `take_effects()`, then carry them out.
//! 3. `render(out, now)` to draw if a frame is due.
//! 4. `next_frame_at()` says when the next frame is due, so the host can sleep until
//!    then (or until the next event) and nothing redraws while idle.
//!
//! `now` is a [`Duration`] since the program started. A real host passes the
//! elapsed time of an `Instant`; a test passes virtual time.
//!
//! [`run`] is a blocking loop for simple synchronous apps: it enters the
//! terminal, reads input on a thread, and calls a [`Host`] for each effect.
//!
//! Frames are drawn only when something changed or a frame was requested, at
//! most `max_fps` times a second. Changed means the model's view differs from
//! the last drawn one (or new scrollback is waiting), so an event that changes
//! nothing on screen draws nothing.
//!
//! A model can also report its status to the terminal ([`Model::statuses`],
//! OSC 7501 records; see [`status`](crate::status)). Each record is written
//! between frames, only when it differs from the last one written for its id,
//! a record that leaves the list is cleared, and [`Model::exit_status`] is
//! written when the program leaves the terminal.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::input::{Input, MouseEvent};
use crate::layout::{Block, HitId, Size};
use crate::status::{ProgramStatus, State};
use crate::term::{InputReader, Options, Terminal};
use crate::text::Line;

/// The app: state, how it responds to events, and how it looks.
pub trait Model {
    /// App messages: results of effects, timers the app set up itself.
    type Msg: Send + 'static;
    /// Work the host carries out, such as submitting a prompt or cancelling.
    type Effect;

    /// Start, once, before the first frame and before any event: ask for the
    /// first work, such as loading data, with [`Cx::effect`]. [`Cx::now`] is
    /// zero. The default does nothing.
    fn init(&mut self, _cx: &mut Cx<Self::Effect>) {}

    /// Respond to one event. Record effects, scrollback, frame requests, and
    /// quitting in `cx`.
    fn update(&mut self, event: Event<Self::Msg>, cx: &mut Cx<Self::Effect>);

    /// The live area for a terminal of `size`, with its hit regions and
    /// cursor.
    fn view(&self, size: Size) -> Block;

    /// Whether to take the mouse now, so that clicks and the wheel arrive as
    /// [`Input::Mouse`]. It may change while the program runs. The terminal's
    /// own scrolling and text selection stop working while it is on, so the
    /// default is `false`.
    fn mouse(&self) -> bool {
        false
    }

    /// A full-screen view for a terminal of `size`, such as a transcript the
    /// user opened. While it is `Some`, the program shows it on the
    /// terminal's alternate screen instead of the live area, and holds
    /// scrollback until it closes; the conversation underneath is untouched.
    /// The default is `None`.
    fn screen(&self, _size: Size) -> Option<Block> {
        None
    }

    /// What the program is doing, for the terminal's tab or window: the root
    /// record (no id) and any child records, one per id. The program writes
    /// each record when it differs from the last one written for its id, and
    /// writes `clear` for a child id that leaves the list. A root that leaves
    /// the list is not cleared, since that would clear every record; report
    /// `clear` to do that. A record that cannot be encoded is not written.
    /// The default reports nothing.
    fn statuses(&self) -> Vec<ProgramStatus> {
        Vec::new()
    }

    /// The status to leave behind when the program leaves the terminal, such
    /// as `clear`; written by [`Program::finish`]. `None` (the default)
    /// writes nothing.
    fn exit_status(&self) -> Option<ProgramStatus> {
        None
    }
}

/// Something to respond to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event<M> {
    /// Input from the user or the terminal.
    Input(Input),
    /// A frame the model asked for with [`Cx::frame_in`] is due.
    Frame,
    /// An app message.
    App(M),
}

/// What an update asks for. The program reads it after the update returns.
#[derive(Debug)]
pub struct Cx<E> {
    now: Duration,
    size: Size,
    effects: Vec<E>,
    prints: Vec<Line>,
    frame_at: Option<Duration>,
    quitting: bool,
}

impl<E> Cx<E> {
    fn new(now: Duration, size: Size) -> Self {
        Self {
            now,
            size,
            effects: Vec::new(),
            prints: Vec::new(),
            frame_at: None,
            quitting: false,
        }
    }

    /// Time since the program started. Virtual in tests.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// The terminal's size, after any resize in this event.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Ask the host to carry out `effect`. Effects run in the order asked.
    pub fn effect(&mut self, effect: E) {
        self.effects.push(effect);
    }

    /// Print lines above the live area, into the terminal's scrollback, in
    /// order. They are printed at the next draw.
    pub fn print(&mut self, lines: impl IntoIterator<Item = Line>) {
        self.prints.extend(lines);
    }

    /// Ask for [`Event::Frame`] after `delay`. When several requests are
    /// pending, the earliest one wins.
    pub fn frame_in(&mut self, delay: Duration) {
        let at = self.now + delay;
        self.frame_at = Some(self.frame_at.map_or(at, |pending| pending.min(at)));
    }

    /// Stop after this event. The host then calls [`Program::finish`].
    pub fn quit(&mut self) {
        self.quitting = true;
    }
}

/// Draws frames. The render module's `Inline` implements this.
pub trait Renderer {
    /// Draw one frame: print `scrollback` above the live area, then show
    /// `live` at the bottom of a `screen`-sized terminal, writing only what
    /// changed.
    fn draw(
        &mut self,
        out: &mut dyn Write,
        screen: Size,
        scrollback: &[Line],
        live: &Block,
    ) -> io::Result<()>;

    /// The terminal changed size. The next draw should account for rewrapped
    /// output.
    fn resized(&mut self, screen: Size);

    /// Erase whatever the renderer has drawn.
    fn clear(&mut self, out: &mut dyn Write) -> io::Result<()>;

    /// Show `view` on the alternate screen, switching to it first. Only its
    /// first `screen.height` rows are shown.
    fn draw_screen(&mut self, out: &mut dyn Write, screen: Size, view: &Block) -> io::Result<()>;

    /// Go back from the alternate screen, if it is shown, to the live area as
    /// it was; the next draw repaints the live area.
    fn leave_screen(&mut self, out: &mut dyn Write) -> io::Result<()>;

    /// Start or stop keeping track of where on the screen the live area is.
    /// Starting asks the terminal for its cursor in the next frame. The
    /// default does nothing.
    fn locate(&mut self, _on: bool) {}

    /// The terminal's answer: its cursor was on `row` when it was asked.
    fn located(&mut self, _row: u16) {}

    /// The screen row the live area starts on, when it is known.
    fn live_top(&self) -> Option<u16> {
        None
    }
}

/// The default cap on frames per second.
pub(crate) const DEFAULT_MAX_FPS: u32 = 60;

/// A model, a renderer, and the state between them. See the module docs for
/// how a host drives it.
pub struct Program<M: Model, R: Renderer> {
    model: M,
    renderer: R,
    size: Size,
    /// The latest time the host gave.
    now: Duration,
    min_interval: Duration,
    effects: Vec<M::Effect>,
    /// Lines printed by updates and not drawn yet.
    scrollback: Vec<Line>,
    /// The full-screen view as last drawn, while one is shown.
    drawn_view: Option<Block>,
    /// The live area as last drawn, and the screen it was drawn on.
    drawn: Option<Block>,
    drawn_screen: Size,
    last_draw: Option<Duration>,
    /// The earliest frame the model asked for and that has not run yet.
    frame_at: Option<Duration>,
    /// The last status report written for each record (`None` is the root),
    /// so an unchanged one is not repeated and one that leaves is cleared.
    reported: BTreeMap<Option<String>, Reported>,
    /// Something may have changed since the last draw.
    dirty: bool,
    /// Draw even when the view is unchanged (after a resize).
    force: bool,
    /// The renderer is keeping track of the live area for the mouse.
    locating: bool,
    quitting: bool,
}

/// A status record as last written.
#[derive(Debug)]
struct Reported {
    bytes: Vec<u8>,
    /// Its app, which a `clear` for it repeats.
    app: Option<String>,
}

impl<M: Model, R: Renderer> Program<M, R> {
    /// A program for `model`, drawn by `renderer`, on a `size` terminal. It
    /// calls [`Model::init`] at time zero, so the effects it asked for are
    /// waiting. The first call to [`render`](Self::render) draws.
    pub fn new(model: M, renderer: R, size: Size) -> Self {
        let mut program = Self {
            model,
            renderer,
            size,
            now: Duration::ZERO,
            min_interval: frame_interval(DEFAULT_MAX_FPS),
            effects: Vec::new(),
            scrollback: Vec::new(),
            drawn: None,
            drawn_screen: size,
            last_draw: None,
            frame_at: None,
            reported: BTreeMap::new(),
            drawn_view: None,
            dirty: true,
            force: true,
            locating: false,
            quitting: false,
        };
        let mut cx = Cx::new(Duration::ZERO, size);
        program.model.init(&mut cx);
        program.take(cx);
        program
    }

    /// Cap frames at `fps` per second (at least 1). The default is 60.
    #[must_use]
    pub fn max_fps(mut self, fps: u32) -> Self {
        self.min_interval = frame_interval(fps);
        self
    }

    /// The model.
    pub fn model(&self) -> &M {
        &self.model
    }

    /// The model, mutably. Schedule a frame so the next eligible render checks
    /// for changes; an unchanged view still writes nothing.
    pub fn model_mut(&mut self) -> &mut M {
        self.dirty = true;
        &mut self.model
    }

    /// The renderer, for tests that read what it drew.
    pub fn renderer(&self) -> &R {
        &self.renderer
    }

    /// The renderer, mutably.
    pub fn renderer_mut(&mut self) -> &mut R {
        &mut self.renderer
    }

    /// Respond to `event` at `now`.
    ///
    /// A mouse event gets its `hit` from the last drawn frame. A resize updates
    /// the size and tells the renderer before the model sees it.
    pub fn handle(&mut self, event: Event<M::Msg>, now: Duration) {
        self.now = now;
        let event = match event {
            Event::Input(Input::CursorRow(row)) => {
                self.renderer.located(row);
                // The renderer may have to ask again.
                self.force = true;
                self.dirty = true;
                return;
            }
            Event::Input(Input::Resize(size)) => {
                self.size = size;
                self.renderer.resized(size);
                self.force = true;
                Event::Input(Input::Resize(size))
            }
            Event::Input(Input::Mouse(mouse)) => Event::Input(Input::Mouse(MouseEvent {
                hit: self.hit_at(mouse.column, mouse.row),
                ..mouse
            })),
            other => other,
        };
        self.dispatch(event);
    }

    /// Whether the model wants the mouse. The host turns the terminal's mouse
    /// reports on or off to match, and passes the terminal's
    /// [`Input::CursorRow`] on to [`handle`](Self::handle), so clicks find the
    /// row they are on. [`run_on`] does both. Without an answer, the live area
    /// is taken to be the bottom rows of the screen.
    pub fn track_mouse(&mut self) -> bool {
        let on = self.model.mouse();
        if on != self.locating {
            self.locating = on;
            self.renderer.locate(on);
            self.force = true;
            self.dirty = true;
        }
        on
    }

    /// The effects asked for since the last call, in order.
    pub fn take_effects(&mut self) -> Vec<M::Effect> {
        std::mem::take(&mut self.effects)
    }

    /// True while effects wait to be taken with
    /// [`take_effects`](Self::take_effects).
    pub fn has_effects(&self) -> bool {
        !self.effects.is_empty()
    }

    /// True once the model asked to quit.
    pub fn quitting(&self) -> bool {
        self.quitting
    }

    /// When [`render`](Self::render) should next run: now-ish when something
    /// changed (held back to the frame cap), or the earliest requested frame.
    /// `None` when idle. A time at or before the latest `now` means "render
    /// now". Check [`has_effects`](Self::has_effects) too before sleeping: a
    /// frame delivered by `render` can ask for effects.
    pub fn next_frame_at(&self) -> Option<Duration> {
        let changed = self.dirty.then(|| self.not_before(self.now));
        let requested = self.frame_at.map(|at| self.not_before(at));
        match (changed, requested) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Deliver [`Event::Frame`] if one is due at `now`, then draw if the view
    /// or the scrollback changed. Returns whether it drew. Nothing runs before
    /// the frame cap allows it.
    pub fn render(&mut self, out: &mut dyn Write, now: Duration) -> io::Result<bool> {
        self.now = now;
        let capped = self
            .last_draw
            .is_some_and(|last| now < last + self.min_interval);
        if capped {
            return Ok(false);
        }
        let frame_due = self.frame_at.is_some_and(|at| at <= now);
        if frame_due {
            self.frame_at = None;
            self.dispatch(Event::Frame);
        } else if !self.dirty {
            return Ok(false);
        }
        let statuses = self.model.statuses();
        self.report(out, statuses)?;
        if let Some(view) = self.model.screen(self.size) {
            // Scrollback waits until the view closes.
            if !self.force && self.drawn_view.as_ref() == Some(&view) {
                self.dirty = false;
                return Ok(false);
            }
            self.renderer.draw_screen(out, self.size, &view)?;
            self.drawn_view = Some(view);
            self.last_draw = Some(now);
            self.dirty = false;
            self.force = false;
            return Ok(true);
        }
        if self.drawn_view.take().is_some() {
            self.renderer.leave_screen(out)?;
            self.force = true;
        }
        let live = self.model.view(self.size);
        if self.scrollback.is_empty() && !self.force && self.drawn.as_ref() == Some(&live) {
            self.dirty = false;
            return Ok(false);
        }
        let scrollback = std::mem::take(&mut self.scrollback);
        if let Err(error) = self.renderer.draw(out, self.size, &scrollback, &live) {
            // Keep the lines for the next attempt.
            self.scrollback = scrollback;
            self.dirty = true;
            return Err(error);
        }
        self.drawn = Some(live);
        self.drawn_screen = self.size;
        self.last_draw = Some(now);
        self.dirty = false;
        self.force = false;
        Ok(true)
    }

    /// For exit: write the model's exit status, print pending scrollback and
    /// `farewell`, then erase the live area. The renderer is not cleared, so
    /// the printed conversation stays on screen.
    pub fn finish(&mut self, out: &mut dyn Write, farewell: &[Line]) -> io::Result<()> {
        if self.drawn_view.take().is_some() {
            self.renderer.leave_screen(out)?;
        }
        if let Some(status) = self.model.exit_status() {
            self.write_status(out, &status)?;
        }
        let mut scrollback = std::mem::take(&mut self.scrollback);
        scrollback.extend(farewell.iter().cloned());
        let empty = Block::new(self.size.width);
        self.renderer.draw(out, self.size, &scrollback, &empty)?;
        self.drawn = Some(empty);
        self.drawn_screen = self.size;
        self.dirty = false;
        self.force = false;
        Ok(())
    }

    /// Write `clear` for each child record that left `statuses`, then each
    /// record in `statuses` that changed.
    fn report(&mut self, out: &mut dyn Write, statuses: Vec<ProgramStatus>) -> io::Result<()> {
        let gone: Vec<(String, Option<String>)> = self
            .reported
            .iter()
            .filter_map(|(id, last)| {
                let id = id.as_ref()?;
                let listed = statuses.iter().any(|status| status.id() == Some(id));
                (!listed).then(|| (id.clone(), last.app.clone()))
            })
            .collect();
        for (id, app) in gone {
            let mut clear = ProgramStatus::new(State::Clear).with_id(id.clone());
            if let Some(app) = app {
                clear = clear.with_app(app);
            }
            self.write_status(out, &clear)?;
            self.reported.remove(&Some(id));
        }
        for status in &statuses {
            self.write_status(out, status)?;
        }
        Ok(())
    }

    /// Write `status` unless it is what was last written for its id or
    /// cannot be encoded.
    fn write_status(&mut self, out: &mut dyn Write, status: &ProgramStatus) -> io::Result<()> {
        let Ok(bytes) = status.encode() else {
            return Ok(());
        };
        let id = status.id().map(str::to_owned);
        if self
            .reported
            .get(&id)
            .is_some_and(|last| last.bytes == bytes)
        {
            return Ok(());
        }
        out.write_all(&bytes)?;
        let app = status.app().map(str::to_owned);
        self.reported.insert(id, Reported { bytes, app });
        Ok(())
    }

    /// Run the model on one event and keep what it recorded.
    fn dispatch(&mut self, event: Event<M::Msg>) {
        let mut cx = Cx::new(self.now, self.size);
        self.model.update(event, &mut cx);
        self.take(cx);
    }

    /// Keep what an update or [`Model::init`] asked for.
    fn take(&mut self, cx: Cx<M::Effect>) {
        self.effects.extend(cx.effects);
        self.scrollback.extend(cx.prints);
        if let Some(at) = cx.frame_at {
            self.frame_at = Some(self.frame_at.map_or(at, |pending| pending.min(at)));
        }
        self.quitting |= cx.quitting;
        self.dirty = true;
    }

    /// The hit region of the last drawn frame under a screen cell.
    ///
    /// Where the renderer does not know the live area's row, it is taken to sit
    /// at the bottom of the screen, which holds once it has filled the screen
    /// or the conversation has scrolled. Only the last `height - 1` rows of a
    /// taller block are on screen, as the renderer keeps.
    fn hit_at(&self, column: u16, row: u16) -> Option<HitId> {
        if self.drawn_view.is_some() {
            return None;
        }
        let drawn = self.drawn.as_ref()?;
        let shown = drawn
            .height()
            .min(self.drawn_screen.height.saturating_sub(1));
        let skipped = drawn.height() - shown;
        let bottom = self.drawn_screen.height.saturating_sub(shown);
        let top = self.renderer.live_top().unwrap_or(bottom);
        if row < top || row - top >= shown {
            return None;
        }
        drawn.hit_at(column, row - top + skipped)
    }

    /// `at`, or the next frame slot under the cap when that is later.
    fn not_before(&self, at: Duration) -> Duration {
        match self.last_draw {
            Some(last) => at.max(last + self.min_interval),
            None => at,
        }
    }
}

/// The time between frames at `fps` frames per second.
pub(crate) fn frame_interval(fps: u32) -> Duration {
    Duration::from_secs(1) / fps.max(1)
}

/// Carries out effects for [`run`]. An effect may send app messages back
/// through `send`, from this thread or from threads it starts.
pub trait Host<M: Model> {
    /// Carry out one effect.
    fn perform(&mut self, effect: M::Effect, send: &mpsc::Sender<M::Msg>);
}

/// The host for a model that asks for no effects.
impl<M: Model<Effect = Infallible>> Host<M> for () {
    fn perform(&mut self, effect: Infallible, _send: &mpsc::Sender<M::Msg>) {
        match effect {}
    }
}

/// Run `model` on standard input and output until it quits. See [`run_on`].
pub fn run<M, R, H>(model: M, renderer: R, host: &mut H) -> io::Result<Program<M, R>>
where
    M: Model,
    R: Renderer,
    H: Host<M>,
{
    run_on(io::stdin(), io::stdout(), model, renderer, host)
}

/// Run `model` on the real terminal until it quits, then return the program.
///
/// The terminal is entered for the duration of the call and restored on
/// return, including after an error or a panic. Input is read on a thread,
/// which has stopped by then, so a program run next, such as `ssh`, gets every
/// key. Draw on standard error to keep a piped standard output clean:
///
/// ```no_run
/// # use termui::{input::Input, layout::{Block, Size}, render::Inline, runtime::*};
/// # struct Picker;
/// # impl Model for Picker {
/// #     type Msg = ();
/// #     type Effect = std::convert::Infallible;
/// #     fn update(&mut self, _: Event<()>, cx: &mut Cx<Self::Effect>) { cx.quit() }
/// #     fn view(&self, size: Size) -> Block { Block::new(size.width) }
/// # }
/// # let renderer = Inline::new(termui::term::detect_colors().depth);
/// let picked = run_on(std::io::stdin(), std::io::stderr(), Picker, renderer, &mut ())?;
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// Use the step API instead when the host has its own event loop.
pub fn run_on<M, R, H>(
    input: impl AsFd,
    output: impl AsFd,
    model: M,
    renderer: R,
    host: &mut H,
) -> io::Result<Program<M, R>>
where
    M: Model,
    R: Renderer,
    H: Host<M>,
{
    let input = input.as_fd().try_clone_to_owned()?;
    let output = output.as_fd().try_clone_to_owned()?;
    let mut out = std::fs::File::from(output.try_clone()?);
    let closed = || io::Error::other("the event channel closed");
    let terminal = Terminal::enter_on(input.try_clone()?, output.try_clone()?, Options::default())?;
    let (events_tx, events) = mpsc::channel::<Event<M::Msg>>();
    let input_tx = events_tx.clone();
    // Declared after `terminal`, so it stops before the terminal is restored.
    let _reader = InputReader::spawn_on(input, output, move |input| {
        let _ = input_tx.send(Event::Input(input));
    })?;
    let (msg_tx, msg_rx) = mpsc::channel::<M::Msg>();
    thread::Builder::new()
        .name("termui-app".into())
        .spawn(move || {
            for msg in msg_rx {
                if events_tx.send(Event::App(msg)).is_err() {
                    break;
                }
            }
        })?;

    let mut program = Program::new(model, renderer, terminal.size());
    let started = Instant::now();
    loop {
        let next = match program.next_frame_at() {
            None => Some(events.recv().map_err(|_| closed())?),
            Some(at) => match events.recv_timeout(at.saturating_sub(started.elapsed())) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Err(closed()),
            },
        };
        let now = started.elapsed();
        if let Some(event) = next {
            program.handle(event, now);
        }
        // Take everything that arrived during the wait, then draw once.
        while let Ok(event) = events.try_recv() {
            program.handle(event, now);
        }
        for effect in program.take_effects() {
            host.perform(effect, &msg_tx);
        }
        // `finish` prints what is waiting and erases the live area. Drawing it
        // again first could push that off the screen.
        if program.quitting() {
            break;
        }
        terminal.set_mouse(program.track_mouse())?;
        program.render(&mut out, started.elapsed())?;
        // A frame the render delivered may have asked for effects.
        for effect in program.take_effects() {
            host.perform(effect, &msg_tx);
        }
        if program.quitting() {
            break;
        }
    }
    program.finish(&mut out, &[])?;
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
    use crate::status::{ProgramStatus, State, reports_in};

    /// A model whose view shows its text and frame count, with an "ok" button
    /// below. Keys append to the text, and messages print or schedule frames.
    #[derive(Default)]
    struct Probe {
        text: String,
        frames: u32,
        sizes: Vec<Size>,
        hits: Vec<Option<HitId>>,
        statuses: Vec<ProgramStatus>,
    }

    enum Msg {
        Print(&'static str),
        Schedule(Duration),
        Statuses(Vec<ProgramStatus>),
        Stop,
    }

    impl Model for Probe {
        type Msg = Msg;
        type Effect = String;

        fn update(&mut self, event: Event<Msg>, cx: &mut Cx<String>) {
            match event {
                Event::Input(Input::Key(KeyEvent {
                    code: KeyCode::Char(ch),
                    ..
                })) => {
                    self.text.push(ch);
                    cx.effect(format!("key {ch}"));
                }
                Event::Input(Input::Mouse(mouse)) => self.hits.push(mouse.hit),
                Event::Input(Input::Resize(size)) => {
                    self.sizes.push(size);
                    cx.effect(format!("resized {}x{}", size.width, size.height));
                }
                Event::Input(_) => {}
                Event::Frame => self.frames += 1,
                Event::App(Msg::Print(text)) => cx.print([Line::raw(text)]),
                Event::App(Msg::Schedule(delay)) => cx.frame_in(delay),
                Event::App(Msg::Statuses(statuses)) => self.statuses = statuses,
                Event::App(Msg::Stop) => cx.quit(),
            }
        }

        fn statuses(&self) -> Vec<ProgramStatus> {
            self.statuses.clone()
        }

        fn exit_status(&self) -> Option<ProgramStatus> {
            (!self.statuses.is_empty()).then(|| ProgramStatus::new(State::Clear).with_app("probe"))
        }

        fn view(&self, size: Size) -> Block {
            let mut block = Block::new(size.width);
            block.push_hit(
                format!("{} frames {}", self.text, self.frames),
                HitId::new("text", 0),
            );
            block.push_hit(Line::raw("[ok]"), HitId::new("ok", 0));
            block
        }
    }

    /// Records every draw and resize.
    #[derive(Default)]
    struct Recorder {
        draws: Vec<Draw>,
        resized: Vec<Size>,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct Draw {
        screen: Size,
        scrollback: Vec<String>,
        live: Vec<String>,
    }

    fn text_of(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    impl Renderer for Recorder {
        fn draw(
            &mut self,
            _out: &mut dyn Write,
            screen: Size,
            scrollback: &[Line],
            live: &Block,
        ) -> io::Result<()> {
            self.draws.push(Draw {
                screen,
                scrollback: scrollback.iter().map(text_of).collect(),
                live: live.lines().iter().map(text_of).collect(),
            });
            Ok(())
        }

        fn resized(&mut self, screen: Size) {
            self.resized.push(screen);
        }

        fn clear(&mut self, _out: &mut dyn Write) -> io::Result<()> {
            Ok(())
        }

        fn draw_screen(
            &mut self,
            _out: &mut dyn Write,
            screen: Size,
            view: &Block,
        ) -> io::Result<()> {
            self.draws.push(Draw {
                screen,
                scrollback: vec!["<screen>".into()],
                live: view.lines().iter().map(text_of).collect(),
            });
            Ok(())
        }

        fn leave_screen(&mut self, _out: &mut dyn Write) -> io::Result<()> {
            self.draws.push(Draw {
                screen: Size::new(0, 0),
                scrollback: vec!["<leave>".into()],
                live: Vec::new(),
            });
            Ok(())
        }
    }

    const SCREEN: Size = Size::new(40, 10);

    fn program() -> Program<Probe, Recorder> {
        Program::new(Probe::default(), Recorder::default(), SCREEN)
    }

    /// The start of the `n`th frame slot under the default frame cap.
    fn slot(n: u32) -> Duration {
        frame_interval(DEFAULT_MAX_FPS) * n
    }

    fn key(ch: char) -> Event<Msg> {
        Event::Input(Input::Key(KeyEvent::new(
            KeyCode::Char(ch),
            KeyModifiers::NONE,
        )))
    }

    fn click_at(column: u16, row: u16) -> Event<Msg> {
        Event::Input(Input::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
            hit: None,
        }))
    }

    fn render(program: &mut Program<Probe, Recorder>, at: Duration) -> bool {
        program
            .render(&mut io::sink(), at)
            .expect("writing to a sink never fails")
    }

    #[test]
    fn many_events_in_one_pass_draw_once() {
        let mut program = program();
        for _ in 0..20 {
            program.handle(key('a'), slot(0));
        }
        assert!(render(&mut program, slot(0)));
        let draws = &program.renderer().draws;
        assert_eq!(draws.len(), 1);
        assert_eq!(program.model().text.len(), 20, "every key was applied");
        assert_eq!(draws[0].live[0], format!("{} frames 0", "a".repeat(20)));
    }

    #[test]
    fn nothing_is_drawn_when_nothing_changed_or_was_requested() {
        let mut program = program();
        assert!(render(&mut program, slot(0)), "the first frame draws");
        // Focus changes nothing on screen, so no frame is needed.
        program.handle(Event::Input(Input::Focus(true)), slot(0));
        assert!(!render(&mut program, slot(1)));
        assert!(!render(&mut program, slot(2)));
        assert_eq!(program.renderer().draws.len(), 1);
        assert_eq!(program.next_frame_at(), None, "idle means no next frame");
    }

    #[test]
    fn mutating_the_model_schedules_a_frame_without_an_input_event() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        assert_eq!(program.next_frame_at(), None);
        program.model_mut().text = "changed".into();
        assert!(program.next_frame_at().is_some());
        assert!(
            !render(&mut program, slot(1) / 2),
            "the frame cap still applies"
        );
        assert!(render(&mut program, slot(1)));
        assert_eq!(program.renderer().draws[1].live[0], "changed frames 0");
        assert_eq!(program.next_frame_at(), None);

        // Mutable access without a visible change need not write another frame.
        let _ = program.model_mut();
        assert!(!render(&mut program, slot(2)));
        assert_eq!(program.renderer().draws.len(), 2);
    }

    #[test]
    fn frames_are_capped_at_the_default_rate() {
        let mut program = program();
        assert!(render(&mut program, Duration::ZERO));
        let cap = frame_interval(DEFAULT_MAX_FPS);
        program.handle(key('b'), cap / 2);
        assert_eq!(program.next_frame_at(), Some(cap));
        assert!(
            !render(&mut program, cap / 2),
            "too soon after the last frame"
        );
        assert!(render(&mut program, cap));
        assert_eq!(program.renderer().draws.len(), 2);
    }

    #[test]
    fn the_frame_cap_can_be_changed() {
        let fps = DEFAULT_MAX_FPS / 6;
        let cap = frame_interval(fps);
        let mut program = program().max_fps(fps);
        assert!(render(&mut program, Duration::ZERO));
        program.handle(key('b'), slot(1));
        assert_eq!(program.next_frame_at(), Some(cap));
        assert!(!render(&mut program, cap - slot(1)), "under the new cap");
        assert!(render(&mut program, cap));
    }

    #[test]
    fn a_requested_frame_fires_at_its_virtual_time() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        program.handle(Event::App(Msg::Schedule(slot(2))), slot(0));
        assert!(!render(&mut program, slot(1) / 2), "held to the frame cap");
        assert!(!render(&mut program, slot(1)), "the frame is not due yet");
        assert_eq!(program.model().frames, 0);
        assert!(render(&mut program, slot(2)));
        assert_eq!(program.model().frames, 1);
        assert_eq!(program.renderer().draws[1].live[0].trim(), "frames 1");
        assert_eq!(program.next_frame_at(), None);
    }

    #[test]
    fn the_earliest_frame_request_wins() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        program.handle(Event::App(Msg::Schedule(slot(3))), slot(0));
        program.handle(Event::App(Msg::Schedule(slot(2))), slot(0));
        assert!(!render(&mut program, slot(1)));
        assert_eq!(program.model().frames, 0);
        assert!(render(&mut program, slot(2)));
        assert_eq!(program.model().frames, 1);
        assert!(!render(&mut program, slot(3)), "the later request is gone");
        assert_eq!(program.model().frames, 1);
    }

    #[test]
    fn scrollback_prints_in_order_and_each_line_is_drawn_once() {
        let mut program = program();
        program.handle(Event::App(Msg::Print("one")), slot(0));
        program.handle(Event::App(Msg::Print("two")), slot(0));
        assert!(render(&mut program, slot(0)));
        program.handle(Event::App(Msg::Print("three")), slot(0));
        assert!(render(&mut program, slot(1)));
        let draws = &program.renderer().draws;
        assert_eq!(draws[0].scrollback, ["one", "two"]);
        assert_eq!(draws[1].scrollback, ["three"]);
    }

    #[test]
    fn finish_prints_pending_lines_and_farewell_then_erases_the_live_area() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        program.handle(Event::App(Msg::Print("four")), slot(0));
        program
            .finish(&mut io::sink(), &[Line::raw("bye")])
            .expect("writing to a sink never fails");
        let last = program.renderer().draws.last().expect("finish draws");
        assert_eq!(last.scrollback, ["four", "bye"]);
        assert!(last.live.is_empty());
    }

    #[test]
    fn quit_is_reported_after_the_event_that_asked_for_it() {
        let mut program = program();
        assert!(!program.quitting());
        program.handle(Event::App(Msg::Stop), slot(0));
        assert!(program.quitting());
    }

    #[test]
    fn effects_come_out_in_the_order_they_were_asked_for() {
        let mut program = program();
        program.handle(key('a'), slot(0));
        program.handle(key('b'), slot(0));
        program.handle(Event::Input(Input::Resize(Size::new(30, 5))), slot(0));
        assert_eq!(program.take_effects(), ["key a", "key b", "resized 30x5"]);
        assert!(program.take_effects().is_empty());
    }

    #[test]
    fn mouse_events_get_the_hit_of_the_last_drawn_frame() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        // The view is two rows, text then the button, and the live area is
        // the bottom two rows of a ten-row screen.
        program.handle(click_at(1, 9), slot(0));
        program.handle(click_at(1, 8), slot(0));
        program.handle(click_at(1, 0), slot(0));
        assert_eq!(
            program.model().hits,
            [Some(HitId::new("ok", 0)), Some(HitId::new("text", 0)), None]
        );
    }

    #[test]
    fn hits_follow_the_rows_a_short_screen_keeps() {
        let mut program = program();
        // A two-row screen shows only the last row of the two-row view.
        program.handle(Event::Input(Input::Resize(Size::new(40, 2))), slot(0));
        assert!(render(&mut program, slot(0)));
        program.handle(click_at(1, 1), slot(0));
        program.handle(click_at(1, 0), slot(0));
        assert_eq!(program.model().hits, [Some(HitId::new("ok", 0)), None]);
    }

    #[test]
    fn a_mouse_event_before_any_draw_has_no_hit() {
        let mut program = program();
        program.handle(click_at(1, 9), slot(0));
        assert_eq!(program.model().hits, [None]);
    }

    #[test]
    fn resizes_reach_the_renderer_and_the_model_and_force_a_draw() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        program.handle(Event::Input(Input::Resize(Size::new(100, 30))), slot(0));
        assert_eq!(program.renderer().resized, [Size::new(100, 30)]);
        assert_eq!(program.model().sizes, [Size::new(100, 30)]);
        assert!(render(&mut program, slot(1)));
        assert_eq!(program.renderer().draws[1].screen, Size::new(100, 30));
    }

    #[test]
    fn the_model_sees_the_size_after_a_resize() {
        let mut program = program();
        program.handle(Event::Input(Input::Resize(Size::new(60, 12))), slot(0));
        assert_eq!(program.take_effects(), ["resized 60x12"]);
        assert!(render(&mut program, slot(0)));
        assert_eq!(program.renderer().draws[0].screen, Size::new(60, 12));
    }

    fn status(state: State) -> Event<Msg> {
        statuses([ProgramStatus::new(state).with_app("probe")])
    }

    fn statuses(list: impl IntoIterator<Item = ProgramStatus>) -> Event<Msg> {
        Event::App(Msg::Statuses(list.into_iter().collect()))
    }

    /// A child record for `id`, working on `msg`.
    fn child(id: &str, msg: &str) -> ProgramStatus {
        ProgramStatus::new(State::Working)
            .with_id(id)
            .with_app("probe")
            .with_msg(msg)
    }

    fn root(state: State) -> ProgramStatus {
        ProgramStatus::new(state).with_app("probe")
    }

    /// Render at `at` into a buffer and return the status reports written.
    fn reports(program: &mut Program<Probe, Recorder>, at: Duration) -> Vec<String> {
        let mut out = Vec::new();
        program.render(&mut out, at).unwrap();
        reports_in(&out)
    }

    #[test]
    fn a_status_is_written_when_it_changes_and_never_again_per_frame() {
        let mut program = program();
        assert!(
            reports(&mut program, slot(0)).is_empty(),
            "no status, no report"
        );
        program.handle(status(State::Working), slot(0));
        assert_eq!(reports(&mut program, slot(1)), ["state=working:app=probe"]);
        // Frames and changes that leave the status alone write no report.
        program.handle(key('a'), slot(1));
        program.handle(Event::App(Msg::Schedule(slot(1))), slot(1));
        assert!(reports(&mut program, slot(2)).is_empty());
        assert!(reports(&mut program, slot(3)).is_empty());
        program.handle(status(State::Working), slot(3));
        assert!(reports(&mut program, slot(4)).is_empty(), "the same status");
        program.handle(status(State::Done), slot(4));
        assert_eq!(reports(&mut program, slot(5)), ["state=done:app=probe"]);
        assert_eq!(
            program.renderer().draws.len(),
            2,
            "the key drew, the statuses did not"
        );
    }

    #[test]
    fn a_status_change_alone_is_written_without_a_draw() {
        let mut program = program();
        assert!(render(&mut program, slot(0)));
        program.handle(status(State::Idle), slot(0));
        let mut out = Vec::new();
        assert!(
            !program.render(&mut out, slot(1)).unwrap(),
            "the view is unchanged"
        );
        assert_eq!(reports_in(&out), ["state=idle:app=probe"]);
        assert_eq!(program.next_frame_at(), None);
    }

    #[test]
    fn a_status_that_cannot_be_encoded_is_not_written() {
        let mut program = program();
        program.handle(status(State::Working), slot(0));
        assert_eq!(reports(&mut program, slot(0)).len(), 1);
        program.handle(
            statuses([ProgramStatus::new(State::Done).with_id("not valid")]),
            slot(0),
        );
        assert!(reports(&mut program, slot(1)).is_empty());
    }

    #[test]
    fn each_record_in_a_list_is_written_only_when_it_changes() {
        let mut program = program();
        program.handle(
            statuses([
                root(State::Working),
                child("agent/1", "a"),
                child("agent/2", "b"),
            ]),
            slot(0),
        );
        assert_eq!(
            reports(&mut program, slot(0)),
            [
                "state=working:app=probe",
                "state=working:id=agent/1:app=probe:msg=YQ==",
                "state=working:id=agent/2:app=probe:msg=Yg==",
            ]
        );
        // A child changes: only it is written.
        program.handle(
            statuses([
                root(State::Working),
                child("agent/1", "a"),
                child("agent/2", "c"),
            ]),
            slot(0),
        );
        assert_eq!(
            reports(&mut program, slot(1)),
            ["state=working:id=agent/2:app=probe:msg=Yw=="]
        );
        // The root changes: the children are not written again.
        program.handle(
            statuses([
                root(State::Done),
                child("agent/1", "a"),
                child("agent/2", "c"),
            ]),
            slot(1),
        );
        assert_eq!(reports(&mut program, slot(2)), ["state=done:app=probe"]);
        program.handle(key('k'), slot(2));
        assert!(reports(&mut program, slot(3)).is_empty(), "nothing changed");
    }

    #[test]
    fn a_record_that_leaves_the_list_is_cleared_before_the_rest_are_written() {
        let mut program = program();
        let bare = ProgramStatus::new(State::Working).with_id("plain");
        program.handle(
            statuses([root(State::Working), child("agent/1", "a"), bare.clone()]),
            slot(0),
        );
        assert_eq!(reports(&mut program, slot(0)).len(), 3);
        program.handle(statuses([root(State::Done)]), slot(0));
        assert_eq!(
            reports(&mut program, slot(1)),
            [
                "state=clear:id=agent/1:app=probe",
                "state=clear:id=plain",
                "state=done:app=probe",
            ]
        );
        program.handle(key('k'), slot(1));
        assert!(reports(&mut program, slot(2)).is_empty(), "cleared once");
        // A record that comes back is written again.
        program.handle(
            statuses([root(State::Done), child("agent/1", "a")]),
            slot(2),
        );
        assert_eq!(
            reports(&mut program, slot(3)),
            ["state=working:id=agent/1:app=probe:msg=YQ=="]
        );
    }

    #[test]
    fn a_root_that_leaves_the_list_is_not_cleared() {
        // Clearing the root would clear every record beneath it too.
        let mut program = program();
        program.handle(
            statuses([root(State::Working), child("agent/1", "a")]),
            slot(0),
        );
        assert_eq!(reports(&mut program, slot(0)).len(), 2);
        program.handle(statuses([child("agent/1", "a")]), slot(0));
        assert!(reports(&mut program, slot(1)).is_empty());
    }

    #[test]
    fn a_record_that_cannot_be_encoded_does_not_hold_back_the_others() {
        let mut program = program();
        program.handle(
            statuses([
                root(State::Working),
                child("not valid", "a"),
                child("agent/2", "b"),
            ]),
            slot(0),
        );
        assert_eq!(
            reports(&mut program, slot(0)),
            [
                "state=working:app=probe",
                "state=working:id=agent/2:app=probe:msg=Yg==",
            ]
        );
    }

    #[test]
    fn finish_writes_the_exit_status() {
        let mut program = program();
        program.handle(status(State::Working), slot(0));
        assert_eq!(reports(&mut program, slot(0)).len(), 1);
        let mut out = Vec::new();
        program.finish(&mut out, &[]).unwrap();
        assert_eq!(reports_in(&out), ["state=clear:app=probe"]);

        // A model without an exit status writes nothing on exit.
        let mut quiet = self::program();
        let mut out = Vec::new();
        quiet.finish(&mut out, &[]).unwrap();
        assert!(reports_in(&out).is_empty());
    }

    /// Asks for one frame, and reports an effect when it comes.
    struct Poller;

    impl Model for Poller {
        type Msg = ();
        type Effect = &'static str;

        fn update(&mut self, event: Event<()>, cx: &mut Cx<&'static str>) {
            match event {
                Event::App(()) => cx.frame_in(slot(1) / 2),
                Event::Frame => cx.effect("polled"),
                Event::Input(_) => {}
            }
        }

        fn view(&self, size: Size) -> Block {
            Block::new(size.width)
        }
    }

    /// Asks for its first work, a line, and a frame before any event arrives.
    struct Starter;

    impl Model for Starter {
        type Msg = ();
        type Effect = &'static str;

        fn init(&mut self, cx: &mut Cx<&'static str>) {
            assert_eq!((cx.now(), cx.size()), (Duration::ZERO, SCREEN));
            cx.effect("load");
            cx.print([Line::raw("loading")]);
            cx.frame_in(slot(3));
        }

        fn update(&mut self, _event: Event<()>, _cx: &mut Cx<&'static str>) {}

        fn view(&self, size: Size) -> Block {
            Block::new(size.width)
        }
    }

    #[test]
    fn a_model_starts_work_before_any_event() {
        let mut program = Program::new(Starter, Recorder::default(), SCREEN);
        assert_eq!(program.take_effects(), ["load"]);
        let mut out = Vec::new();
        program.render(&mut out, slot(0)).unwrap();
        assert_eq!(program.renderer().draws[0].scrollback, ["loading"]);
        assert_eq!(program.next_frame_at(), Some(slot(3)));
    }

    #[test]
    fn a_model_without_init_asks_for_nothing() {
        let program = program();
        assert!(!program.has_effects());
        assert_eq!(program.model().frames, 0);
    }

    #[test]
    fn effects_from_a_frame_wait_for_the_host_to_take_them() {
        let mut program = Program::new(Poller, Recorder::default(), SCREEN);
        let mut out = Vec::new();
        program.handle(Event::App(()), slot(0));
        program.render(&mut out, slot(0)).unwrap();
        // The frame is due half a slot in; rendering at the next slot
        // delivers it.
        program.render(&mut out, slot(1)).unwrap();
        // The frame's effect waits for the host, so the host must not sleep.
        assert!(program.has_effects());
        assert_eq!(program.take_effects(), ["polled"]);
        assert!(!program.has_effects());
        assert_eq!(program.next_frame_at(), None);
    }
}
