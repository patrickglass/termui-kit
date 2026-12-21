//! A terminal UI library. The package is `termui-kit`; the crate is `termui`.
//!
//! It owns styled text ([`text`]), line-based layout with hit regions
//! ([`layout`]), themes with color fallbacks ([`theme`]), input events
//! ([`input`]), key bindings ([`keys`]), a cell buffer and an inline renderer
//! that writes only what changed ([`render`]), the terminal itself ([`term`]),
//! an Elm-style runtime whose effects are data ([`runtime`]), program status
//! reports for the terminal's tab ([`status`]), reusable widgets
//! ([`widgets`]), and text snapshots for tests ([`testing`]).
//!
//! [`markdown`] draws messages with the same theme. Only [`term`] and
//! [`runtime::run_on`] touch the terminal; everything else can be tested as
//! plain text.

pub mod input;
pub mod keys;
pub mod layout;
pub mod markdown;
pub mod render;
pub mod runtime;
pub mod status;
pub mod term;
pub mod testing;
pub mod text;
pub mod theme;
pub mod widgets;

/// Compiles the README's Rust example.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// Compiles the Rust examples in the guide to starting a program.
#[cfg(doctest)]
#[doc = include_str!("../docs/start-a-cli.md")]
struct StartACli;
