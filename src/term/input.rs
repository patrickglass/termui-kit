//! Terminal input: a reader thread reads the input terminal, decodes its
//! bytes ([`super::decode`]), watches the output terminal's size, and delivers
//! inputs to a sink without letting bursts delay key presses.
//!
//! Wheel ticks, pointer motion, and resizes are coalesced so keys never wait
//! behind a flood of them. A held sample is released when its window passes
//! or as soon as the input queue runs dry, so a single wheel tick or resize is
//! never delayed by the window.
//!
//! A resize is noticed by reading the output terminal's size each time the
//! reader wakes, at least every [`IDLE_POLL`].

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use super::decode::{Decoder, ESC_QUIET};
use crate::input::{Input, KeyEventKind, MouseEventKind};

/// How long the reader waits for input before it checks the stop flag and the
/// output's size.
pub(crate) const IDLE_POLL: Duration = Duration::from_millis(50);

/// How long a held wheel, motion, or resize sample may wait for a newer one:
/// one frame at 60 Hz.
pub(crate) const COALESCE_WINDOW: Duration = Duration::from_millis(16);

/// Wheel ticks and pointer motion are the high-rate streams. Both are held
/// briefly so a flood becomes one event per window; everything else is
/// passed on at once. Times are how long the reader has run; nothing here
/// reads the clock.
#[derive(Default)]
pub(crate) struct Coalescer {
    /// The newest resize, and when it was first held.
    resize: Option<(Input, Duration)>,
    /// The newest pointer motion (move or drag), and when it was first held.
    motion: Option<(Input, Duration)>,
    /// The newest wheel tick, and when it was first held.
    wheel: Option<(Input, Duration)>,
}

impl Coalescer {
    /// Take one input at `now` and return what may be delivered now, in
    /// order. Held samples of other streams come out first, so the order of
    /// what the user did is kept.
    pub(crate) fn push(&mut self, input: Input, now: Duration) -> Vec<Input> {
        match &input {
            Input::Resize(_) => {
                let since = self.resize.as_ref().map_or(now, |(_, since)| *since);
                self.resize = Some((input, since));
                self.due(now)
            }
            Input::Mouse(mouse) if is_motion(mouse.kind) => {
                let since = self.motion.as_ref().map_or(now, |(_, since)| *since);
                self.motion = Some((input, since));
                self.due(now)
            }
            Input::Mouse(mouse) if is_wheel(mouse.kind) => {
                let mut out = Vec::new();
                // A tick in the other direction is not a repeat of the held one.
                let turned = self.wheel.as_ref().is_some_and(
                    |(held, _)| matches!(held, Input::Mouse(held) if held.kind != mouse.kind),
                );
                if turned && let Some((held, _)) = self.wheel.take() {
                    out.push(held);
                }
                let since = self.wheel.as_ref().map_or(now, |(_, since)| *since);
                self.wheel = Some((input, since));
                out.extend(self.due(now));
                out
            }
            _ => {
                let mut out = self.drain();
                out.push(input);
                out
            }
        }
    }

    /// Held samples whose window has passed at `now`.
    pub(crate) fn due(&mut self, now: Duration) -> Vec<Input> {
        let mut out = Vec::new();
        for slot in [&mut self.resize, &mut self.motion, &mut self.wheel] {
            if slot
                .as_ref()
                .is_some_and(|(_, since)| now.saturating_sub(*since) >= COALESCE_WINDOW)
                && let Some((input, _)) = slot.take()
            {
                out.push(input);
            }
        }
        out
    }

    /// Every held sample, at once. Used when the input queue runs dry.
    pub(crate) fn drain(&mut self) -> Vec<Input> {
        [self.resize.take(), self.motion.take(), self.wheel.take()]
            .into_iter()
            .flatten()
            .map(|(input, _)| input)
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.resize.is_none() && self.motion.is_none() && self.wheel.is_none()
    }
}

fn is_motion(kind: MouseEventKind) -> bool {
    matches!(kind, MouseEventKind::Moved | MouseEventKind::Drag(_))
}

fn is_wheel(kind: MouseEventKind) -> bool {
    matches!(
        kind,
        MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight
    )
}

/// Reads terminal input on a thread and hands each event to a sink. Dropping
/// the reader stops the thread and waits for it to finish.
pub struct InputReader {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputReader {
    /// Start reading standard input, with resizes of standard output. `sink`
    /// gets every input in order, except key releases.
    pub fn spawn(sink: impl FnMut(Input) + Send + 'static) -> io::Result<Self> {
        Self::spawn_on(
            io::stdin().as_fd().try_clone_to_owned()?,
            io::stdout().as_fd().try_clone_to_owned()?,
            sink,
        )
    }

    /// Start reading `input`, and report a resize whenever the size of
    /// `output`, the terminal the interface draws on, changes. Input is read
    /// only while the reader runs; neither terminal is otherwise touched.
    pub fn spawn_on(
        input: OwnedFd,
        output: OwnedFd,
        sink: impl FnMut(Input) + Send + 'static,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let mut sink = sink;
        let thread = thread::Builder::new()
            .name("termui-input".into())
            .spawn(move || read_loop(&input, &output, &flag, &mut sink))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panic in the sink would already have been reported on the
            // thread; there is nothing useful to do with it here.
            let _ = thread.join();
        }
    }
}

/// What one wait on the input terminal found.
enum Wait {
    /// Bytes to decode.
    Bytes(usize),
    /// Nothing within the wait.
    Idle,
    /// End of input, or an error that will not go away.
    Closed,
}

fn wait_and_read(input: &OwnedFd, wait: Duration, buffer: &mut [u8]) -> Wait {
    let timeout = Timespec {
        tv_sec: wait.as_secs().try_into().unwrap_or(i64::MAX),
        tv_nsec: wait.subsec_nanos().into(),
    };
    let mut fds = [PollFd::new(input, PollFlags::IN)];
    match poll(&mut fds, Some(&timeout)) {
        Ok(0) => return Wait::Idle,
        Ok(_) => {}
        Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => return Wait::Idle,
        Err(_) => return Wait::Closed,
    }
    let ready = fds[0].revents();
    if !ready.intersects(PollFlags::IN) {
        // Hang-up or an error with nothing left to read.
        return if ready.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL) {
            Wait::Closed
        } else {
            Wait::Idle
        };
    }
    match rustix::io::read(input, &mut *buffer) {
        Ok(0) => Wait::Closed,
        Ok(read) => Wait::Bytes(read),
        Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => Wait::Idle,
        Err(_) => Wait::Closed,
    }
}

fn read_loop(input: &OwnedFd, output: &OwnedFd, stop: &AtomicBool, sink: &mut dyn FnMut(Input)) {
    let mut decoder = Decoder::default();
    let mut coalescer = Coalescer::default();
    let mut size = super::output_size(output);
    let mut buffer = [0_u8; 4096];
    // Times are measured from here. When the last byte arrived: pending
    // bytes are flushed once the input has been quiet for `ESC_QUIET` since
    // then.
    let started = Instant::now();
    let mut last_byte = Duration::ZERO;
    while !stop.load(Ordering::Relaxed) {
        let wait = next_wait(
            !coalescer.is_empty(),
            decoder.awaits_quiet(),
            started.elapsed().saturating_sub(last_byte),
        );
        let found = wait_and_read(input, wait, &mut buffer);
        let now = started.elapsed();
        let resized = super::output_size(output);
        if resized != size {
            size = resized;
            if let Some(size) = size {
                deliver(vec![Input::Resize(size)], &mut coalescer, now, sink);
            }
        }
        match found {
            Wait::Bytes(read) => {
                last_byte = now;
                deliver(decoder.feed(&buffer[..read]), &mut coalescer, now, sink);
            }
            Wait::Idle => {
                if decoder.awaits_quiet() && now.saturating_sub(last_byte) >= ESC_QUIET {
                    deliver(decoder.flush(), &mut coalescer, now, sink);
                }
                for ready in coalescer.drain() {
                    sink(ready);
                }
            }
            Wait::Closed => break,
        }
        for ready in coalescer.due(started.elapsed()) {
            sink(ready);
        }
    }
    deliver(decoder.flush(), &mut coalescer, started.elapsed(), sink);
    for ready in coalescer.drain() {
        sink(ready);
    }
}

/// How long the reader waits for input: not at all while samples are held
/// (only whether more input is queued), until the Esc quiet period is due while an
/// unfinished sequence waits for it, and otherwise [`IDLE_POLL`], so the stop
/// flag and the output's size are checked.
fn next_wait(holding: bool, awaits_quiet: bool, since_last_byte: Duration) -> Duration {
    if holding {
        Duration::ZERO
    } else if awaits_quiet {
        ESC_QUIET.saturating_sub(since_last_byte)
    } else {
        IDLE_POLL
    }
}

/// Pass decoded `inputs` through the coalescer to `sink`, without key releases.
fn deliver(
    inputs: Vec<Input>,
    coalescer: &mut Coalescer,
    now: Duration,
    sink: &mut dyn FnMut(Input),
) {
    for input in inputs {
        if !is_release(&input) {
            for ready in coalescer.push(input, now) {
                sink(ready);
            }
        }
    }
}

fn is_release(input: &Input) -> bool {
    matches!(input, Input::Key(key) if key.kind == KeyEventKind::Release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
    use crate::layout::Size;

    fn mouse(kind: MouseEventKind) -> Input {
        Input::Mouse(MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
            hit: None,
        })
    }

    /// A paste waiting for its end, or no pending bytes, waits the idle poll;
    /// so the reader never spins while bytes it cannot resolve are held.
    #[test]
    fn the_reader_waits_the_idle_poll_unless_a_flush_is_due() {
        let long_ago = ESC_QUIET * 2;
        assert_eq!(next_wait(false, false, long_ago), IDLE_POLL);
        assert_eq!(next_wait(false, false, Duration::ZERO), IDLE_POLL);
        assert_eq!(next_wait(false, true, Duration::ZERO), ESC_QUIET);
        assert_eq!(next_wait(false, true, ESC_QUIET / 4), ESC_QUIET * 3 / 4);
        assert_eq!(next_wait(false, true, long_ago), Duration::ZERO);
        assert_eq!(next_wait(true, false, long_ago), Duration::ZERO);
    }

    #[test]
    fn keys_pass_at_once_and_held_motion_goes_out_first() {
        let t0 = Duration::ZERO;
        let mut coalescer = Coalescer::default();
        assert!(coalescer.push(mouse(MouseEventKind::Moved), t0).is_empty());
        let key = Input::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        let out = coalescer.push(key.clone(), t0 + COALESCE_WINDOW / 16);
        assert_eq!(out, vec![mouse(MouseEventKind::Moved), key]);
        assert!(coalescer.is_empty());
    }

    #[test]
    fn a_click_is_never_held() {
        let mut coalescer = Coalescer::default();
        let click = mouse(MouseEventKind::Down(MouseButton::Left));
        assert_eq!(coalescer.push(click.clone(), Duration::ZERO), vec![click]);
    }

    #[test]
    fn a_motion_flood_keeps_only_the_newest_sample_per_window() {
        let t0 = Duration::ZERO;
        let mut coalescer = Coalescer::default();
        for step in 0..5u16 {
            let at = t0 + COALESCE_WINDOW / 8 * u32::from(step);
            let moved = Input::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: step,
                row: 0,
                modifiers: KeyModifiers::NONE,
                hit: None,
            });
            assert!(coalescer.push(moved, at).is_empty());
        }
        assert!(
            coalescer.due(t0 + COALESCE_WINDOW / 2).is_empty(),
            "within the window, held samples wait"
        );
        let out = coalescer.due(t0 + COALESCE_WINDOW);
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], Input::Mouse(m) if m.column == 4));
    }

    #[test]
    fn wheel_ticks_collapse_but_a_turn_of_direction_is_kept() {
        let t0 = Duration::ZERO;
        let mut coalescer = Coalescer::default();
        assert!(
            coalescer
                .push(mouse(MouseEventKind::ScrollUp), t0)
                .is_empty()
        );
        assert!(
            coalescer
                .push(mouse(MouseEventKind::ScrollUp), t0 + COALESCE_WINDOW / 16)
                .is_empty()
        );
        let out = coalescer.push(mouse(MouseEventKind::ScrollDown), t0 + COALESCE_WINDOW / 8);
        assert_eq!(out, vec![mouse(MouseEventKind::ScrollUp)]);
        assert_eq!(coalescer.drain(), vec![mouse(MouseEventKind::ScrollDown)]);
    }

    #[test]
    fn resize_bursts_deliver_the_last_size() {
        let t0 = Duration::ZERO;
        let mut coalescer = Coalescer::default();
        for width in [100, 101, 102] {
            let at = t0 + COALESCE_WINDOW / 16;
            assert!(
                coalescer
                    .push(Input::Resize(Size::new(width, 30)), at)
                    .is_empty()
            );
        }
        assert_eq!(coalescer.drain(), vec![Input::Resize(Size::new(102, 30))]);
    }

    #[test]
    fn a_held_sample_is_released_by_the_window_even_under_a_flood() {
        let t0 = Duration::ZERO;
        let mut coalescer = Coalescer::default();
        assert!(
            coalescer
                .push(Input::Resize(Size::new(80, 24)), t0)
                .is_empty()
        );
        let later = t0 + COALESCE_WINDOW;
        let out = coalescer.push(Input::Resize(Size::new(81, 24)), later);
        assert_eq!(out, vec![Input::Resize(Size::new(81, 24))]);
    }
}
