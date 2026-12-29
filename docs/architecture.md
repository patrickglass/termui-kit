# How termui works

An app is a `Model`. `update` takes one event and records what it wants in a
`Cx`: effects, lines for the scrollback, a later frame, or quit. `view` returns
the live area as a `Block`. Neither does I/O.

```text
keys, resizes, app messages, frames
        │
        ▼
  Model::update ──► effects ──► Host (your I/O, on your threads)
        │                         │
        ▼                         └─► app messages back in
  Model::view ──► Block ──► Inline ──► only the cells that changed
```

`run` and `run_on` drive this loop for a blocking app. A host with its own loop,
such as an async one, drives `Program` instead: `handle`, `take_effects`,
`render`, and `next_frame_at`, which says how long it may sleep.

## Choices

- **Effects are data,** not closures, so a test reads what a screen asked for.
- **Time is passed in.** Models, spinners, and steps read `Cx::now`, so tests use
  virtual time and nothing sleeps.
- **Text owns its safety.** Control characters are made visible when a span is
  built, so untrusted text cannot drive the terminal. Links are part of a style.
- **termui owns its types** rather than using ratatui's. Its inline viewport has
  a fixed height, and its cells cannot carry a link.
- **Layout is lines, not a widget tree.** A `Block` is lines plus hit regions and
  a cursor, and combining blocks moves all three together.
- **State lives in the app.** A widget holds its own state, `handle` returns
  `Handled` (ignored, consumed, or an action), and `render` draws into a `Block`.

## Text and widths

Graphemes are found in a line's whole text, not span by span, so a combining mark
or joiner at the start of a span joins the grapheme before it, as it does on the
terminal. `Line::width`, `wrap`, `fit`, and the cell buffer share this one
segmentation, so cutting a line into spans never changes what is drawn.

A grapheme takes 0, 1, or 2 cells: its unicode-width, capped at 2. Emoji sequences
take 2 and a letter with combining marks takes 1. The policy is tested against an
emulator; how each real terminal draws these graphemes is not verified.

## Rendering

`Inline` keeps the last frame and writes only the cells that differ, inside a
synchronized update. An unchanged frame writes nothing. Printing to the
scrollback rewinds to the top of the live area, prints, and repaints below. Moves
are relative. It asks the terminal where the cursor is only while the mouse is on, to
find what a click is on. It moves explicitly after a wide grapheme in case the
terminal measures it differently.
The live area is at most one row shorter than the screen. Frames are capped at 60
a second, and nothing is drawn while idle.

A narrower or shorter window can push part of the live area into the scrollback,
where it cannot be redrawn. termui leaves it rather than clearing history that is
not its own.

## The terminal

`Terminal` turns on raw mode, bracketed paste, and the kitty keyboard protocol's
key reports, and turns off only what it turned on, on drop or on panic. One
terminal is entered per process. Input, output, and size come from the
descriptors it is given, never `/dev/tty`. `run_on` stops reading input before it
returns, so a program started next gets every key.

A lone Esc is told apart from an escape sequence by 50 ms of quiet.

## Tests

The renderer is checked against a real terminal emulator: random frames are
drawn, and the emulated screen must equal each frame. `tests/terminal.rs` runs the
terminal guard and input reader on pseudo-terminals, and `tests/console.rs` does on
Windows consoles. `tests/kit.rs` covers the parts screens are built from. There are
no stored snapshots; tests assert on rows, styles, hits, and effects.

## Unsafe code

The calls to the Windows console are all in `src/term/windows_console.rs`, as safe
functions that take and give plain values. It says what to check in a change to it.
The pseudo-consoles that test it are in `tests/pseudo_console`. The compiler refuses
`unsafe` anywhere else, and `tests/unsafe_code.rs` checks that no other file allows it.
