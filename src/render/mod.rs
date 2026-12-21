//! Rendering: cell buffers, the escape sequences that draw a cell's look, and
//! the inline renderer that writes only what changed.
//!
//! Nothing here touches the terminal. Every writer takes a `&mut dyn Write`
//! and receives plain escape sequences: SGR for attributes and colors, OSC 8
//! for hyperlinks, relative cursor moves, column moves (`CSI n G`), erase down
//! (`CSI J`), cursor visibility, and synchronized updates (`CSI ?2026h/l`).
//! The renderer writes plain bytes, so it is testable on an emulator.

mod ansi;
mod buffer;
mod inline;

#[cfg(test)]
mod tests;

pub(crate) use ansi::{color_code, write_lines};
pub use buffer::{Buffer, Cell};
pub use inline::Inline;
