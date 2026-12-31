# termui-kit

Terminal programs people like to use, in Rust. Start with a finished look, set
one color, and spend your time on what the program does.

![A visit to the showcase: plain output beside the same output designed, a database restored with a form, a red question, and live progress, then the whole look changing color](docs/images/tour.svg)

Try it. Nothing it does is real:

```sh
git clone https://github.com/patrickglass/termui-kit && cd termui-kit
cargo run --example showcase
```

## Why design a terminal program?

Because people read it when something is wrong. These two say the same thing:

| Printed | Designed |
| --- | --- |
| <picture><source media="(prefers-color-scheme: light)" srcset="docs/images/showcase-printed-light.svg"><img alt="Eleven log lines, with the failure on the ninth" src="docs/images/showcase-printed-dark.svg"></picture> | <picture><source media="(prefers-color-scheme: light)" srcset="docs/images/showcase-designed-light.svg"><img alt="Two finished steps, one failed, memory in amber, why it failed, and the command to run next" src="docs/images/showcase-designed-dark.svg"></picture> |

On the left you search for the failure. On the right you see what broke, why, and
what to run next. A few habits make that difference, and here they are the
defaults:

- **Color means something.** Your color is for titles, focus, and keys. Green,
  amber, and red are only for state, and each state also has its own mark.
- **Every screen says where you are and what you can press.**
- **Danger looks dangerous.** The band turns red, the safe answer comes first, and
  a second Enter cannot destroy anything.
- **The result stays.** The program draws in place in the normal terminal, then
  leaves its report in the scrollback.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/showcase-question-light.svg">
  <img alt="A question over a dimmed form, under a red band: keep it as it is, or replace orders with data from an hour ago" src="docs/images/showcase-question-dark.svg">
</picture>

## What you get

- **A look.** Dark and light backgrounds, 24-bit, 256, and 16 colors, and
  `NO_COLOR`, from one theme.
- **Whole parts.** Forms that move the focus and check the answers, tables and
  lists that follow live data, filters, steps, progress, dialogs, tabs, Markdown,
  and reports.
- **Tests without a terminal.** A model takes events and returns effects as data.
  The test driver presses keys, clicks, and moves time on an emulated terminal.
- **Small.** No async runtime. macOS, Linux, and Windows 10 or later. The only
  `unsafe` code is the calls to the Windows console.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/showcase-table-light.svg">
  <img alt="A live table of machines sorted by CPU, with states in color and one row selected" src="docs/images/showcase-table-dark.svg">
</picture>

If you know Charm's tools for Go, this does the jobs of Bubble Tea, Lip Gloss,
Bubbles, and Huh in one crate, with the design already chosen. It is younger and
smaller, and favors inline programs over full-screen ones.

## Install

The package is `termui-kit`; in code it is `termui`. Depend on a tag:

```toml
[dependencies]
termui-kit = { git = "https://github.com/patrickglass/termui-kit", tag = "v0.1.0" }

[dev-dependencies]
termui-kit = { git = "https://github.com/patrickglass/termui-kit", tag = "v0.1.0", features = ["testing"] }
```

**Working with a coding agent?** Give it this:

> Build this program's terminal UI on termui-kit. First read
> https://raw.githubusercontent.com/patrickglass/termui-kit/main/docs/start-a-cli.md
> and follow it.

## Start here

```rust,no_run
use std::convert::Infallible;

use termui::input::{Input, KeyCode};
use termui::layout::{Block, Size};
use termui::render::Inline;
use termui::runtime::{Cx, Event, Model, run};
use termui::term::detect_colors;
use termui::theme::{Theme, ThemeSet};
use termui::widgets::band::Band;
use termui::widgets::report::Report;
use termui::widgets::screen::Screen;

struct Counter {
    theme: Theme,
    count: i32,
}

impl Model for Counter {
    type Msg = ();
    type Effect = Infallible; // This one asks for no outside work.

    fn update(&mut self, event: Event<()>, cx: &mut Cx<Infallible>) {
        let Event::Input(Input::Key(key)) = event else { return };
        match key.code {
            KeyCode::Up => self.count += 1,
            KeyCode::Down => self.count -= 1,
            KeyCode::Enter => {
                let report = Report::done(format!("Counted to {}", self.count));
                cx.print(report.lines(&self.theme, cx.size().width));
                cx.quit();
            }
            _ => {}
        }
    }

    fn view(&self, size: Size) -> Block {
        let count = self.count.to_string();
        Screen::new(Band::new("counter"))
            .body(Block::text(size.width, count, &self.theme.accent))
            .keys([("↑↓", "count"), ("enter", "finish")])
            .render(&self.theme, size)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let colors = detect_colors();
    let theme = ThemeSet::builtin().spec("graphite")?.theme(colors)?;
    let model = Counter { theme, count: 0 };
    run(model, Inline::new(colors.depth), &mut ())?;
    Ok(())
}
```

For a whole command, follow [Start a command-line program](docs/start-a-cli.md),
which begins from [`examples/machines.rs`](examples/machines.rs). The example
filters a list, asks before deleting, shows progress from a worker thread, leaves
a report, and tests all of it without a terminal.

```sh
cargo run --example machines
make showcase   # the tour above
make gallery    # every widget, in your terminal's colors
```

## Make it yours

A theme file extends `graphite` and changes what it names. Most apps need three
lines:

```toml
name = "machines"
extends = "graphite"
brand = "#ff7a45"
```

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/showcase-yours-light.svg">
  <img alt="The showcase in orange: band, titles, keys, and focus" src="docs/images/showcase-yours-dark.svg">
</picture>

Your color is made lighter or darker where it would be hard to read, and gets a
place among the 16 colors. "Make it yours" in the showcase tries yours and prints
the file.

Load it with `ThemeSet::builtin()` and `add_str`, or read a folder of users' own
themes with `add_dir`. A misspelled key or an undefined color is an error that
names the file and the place.

The [design system](docs/design-system.md) covers the roles, glyphs, and rules
for laying out a screen.

## What's inside

| Module | What it does |
| --- | --- |
| [`text`](src/text.rs), [`layout`](src/layout.rs) | Styled text measured by grapheme; wrapping, panels, and `Block`: lines with clickable regions and a cursor |
| [`theme`](src/theme/mod.rs) | Roles, fades, and glyphs, resolved for the terminal's colors; TOML files |
| [`widgets`](src/widgets/mod.rs) | Screen, form, band, table, list, filter list, choice, picker, grid, tabs, text input, number input, field, card, steps, meter, spinner, report, and more |
| [`markdown`](src/markdown.rs) | Markdown as terminal lines, including while it streams |
| [`input`](src/input.rs), [`keys`](src/keys.rs) | Key, mouse, and paste events; bindings that write their own help |
| [`runtime`](src/runtime.rs) | `Model`, a blocking `run`, and `Program` for driving it from your own loop |
| [`render`](src/render/mod.rs), [`term`](src/term.rs) | The inline renderer; raw mode that is restored on exit and on panic |
| [`status`](src/status.rs) | Progress reports for the terminal's tab (OSC 7501) |
| [`testing`](src/testing.rs) | Text snapshots, width checks, and the test driver |

Features: `theme-files` (on by default) reads TOML themes, `testing` adds the
driver, and `samples` adds the gallery's sample widgets.
[How it works](docs/architecture.md) explains the runtime and renderer.

## Develop

`make ci` runs the standard checks. Run `make scan` separately to check the
checkout for known dependency vulnerabilities using [Grype](https://oss.anchore.com/docs/installation/grype/).
If Grype is missing from `PATH`, the target uses `go install` to install a
pinned version in `target/tools` and reuses it on subsequent runs.
See [AGENTS.md](AGENTS.md) for the rules a change must keep. To try a local
checkout from another project, without editing it:

```sh
cargo --config 'patch."https://github.com/patrickglass/termui-kit".termui-kit.path="../termui-kit"' test
```

Licensed under the [Apache License 2.0](LICENSE).
