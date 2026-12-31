//! The terminal device on macOS and Linux: file descriptors, through rustix.

use std::io;
pub(crate) use std::os::fd::{AsFd as AsDevice, OwnedFd as OwnedDevice};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcsetattr};

use super::input::Wait;
use crate::layout::Size;

/// A descriptor of its own for `device`.
pub(crate) fn owned(device: impl AsDevice) -> io::Result<OwnedDevice> {
    device.as_fd().try_clone_to_owned()
}

/// The input's settings from before raw mode.
pub(crate) struct Settings(Termios);

impl Settings {
    pub(crate) fn read(input: &OwnedDevice, _: &OwnedDevice) -> io::Result<Self> {
        Ok(Self(tcgetattr(input)?))
    }

    pub(crate) fn enter_raw(&self, input: &OwnedDevice, _: &OwnedDevice) -> io::Result<()> {
        let mut raw = self.0.clone();
        raw.make_raw();
        Ok(tcsetattr(input, OptionalActions::Now, &raw)?)
    }

    pub(crate) fn restore(&self, input: &OwnedDevice, _: &OwnedDevice) -> io::Result<()> {
        Ok(tcsetattr(input, OptionalActions::Now, &self.0)?)
    }
}

/// Write all of `text` to `output`, retrying short and interrupted writes.
pub(crate) fn write_all(output: &OwnedDevice, text: &str) -> io::Result<()> {
    let mut bytes = text.as_bytes();
    while !bytes.is_empty() {
        match rustix::io::write(output, bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => bytes = &bytes[written..],
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub(crate) fn is_terminal(output: impl AsDevice) -> bool {
    rustix::termios::isatty(output)
}

/// The terminal's width and height; either may be zero.
pub(crate) fn size(output: impl AsDevice) -> Option<Size> {
    let size = rustix::termios::tcgetwinsize(output).ok()?;
    Some(Size::new(size.ws_col, size.ws_row))
}

/// Run `write`. A Unix terminal always takes escape sequences.
pub(crate) fn with_escapes<T>(_: &OwnedDevice, write: impl FnOnce() -> T) -> T {
    write()
}

/// The input terminal, as the reader thread reads it.
pub(crate) struct Source(OwnedDevice);

impl Source {
    pub(crate) fn new(input: OwnedDevice) -> Self {
        Self(input)
    }

    pub(crate) fn wait_and_read(&mut self, wait: Duration) -> Wait {
        let timeout = Timespec {
            tv_sec: wait.as_secs().try_into().unwrap_or(i64::MAX),
            tv_nsec: wait.subsec_nanos().into(),
        };
        let mut fds = [PollFd::new(&self.0, PollFlags::IN)];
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
        let mut buffer = [0_u8; 4096];
        match rustix::io::read(&self.0, &mut buffer) {
            Ok(0) => Wait::Closed,
            Ok(read) => Wait::Bytes(buffer[..read].to_vec()),
            Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => Wait::Idle,
            Err(_) => Wait::Closed,
        }
    }
}
