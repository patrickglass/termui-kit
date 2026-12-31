# Start a command-line program

For a person or a coding agent adding a terminal UI to a Rust program with
termui-kit. It takes you to a working, tested, themed command, then lists what to
use for each kind of screen. It needs Rust 1.99, on macOS, Linux, or Windows.

## 1. Copy the starter

In a new program (`cargo new my-cli && cd my-cli`), add the library. The package is
`termui-kit`, and code imports it as `termui`. Do not add `termui` from crates.io;
that is an unrelated project.

```sh
cargo add termui-kit --git https://github.com/patrickglass/termui-kit --tag v0.1.0
cargo add termui-kit --dev --git https://github.com/patrickglass/termui-kit --tag v0.1.0 --features testing
```

Then copy the example and its theme. The `sed` matters: the example's tests are
behind a feature of this repository, and without the change yours never run.

```sh
starter=https://raw.githubusercontent.com/patrickglass/termui-kit/v0.1.0/examples
curl -fsSL "$starter/brand.toml" -o src/brand.toml
curl -fsSL "$starter/machines.rs" | sed 's/all(test, feature = "testing")/test/' > src/main.rs
cargo test    # 2 tests pass
cargo run     # needs a real terminal
```

In a program that already exists, put the same code in a module and call it from the
command that needs it.

## 2. Make it yours

| In the starter | Change it to |
| --- | --- |
| `src/brand.toml` | Your program's `name` and its one `brand` color. Use the same name in `themes.spec("…")`. |
| `MACHINES` | Your data, loaded before `run_on`, or asked for in `Model::init` and sent in as a `Msg`. |
| `enum Stage` | One variant per screen, holding that screen's widgets. |
| `enum Effect` | Everything the program does to the outside world, as data. |
| `enum Msg` | What comes back from that work. |
| `App::key` | What each key does on each screen. |
| `App::view_at` | Each screen: a band, a body, and a line of keys. |
| `Pretend` | The real work, on a thread, sending a `Msg` for each result. |

## 3. Keep these rules

- **Start work in `init`,** which runs once before the first frame, not on the first
  key: a screen that loads its data says so at once.
- **`update` does no work.** No files, network, processes, or clock. Record an
  effect with `cx.effect(…)`, and take the time from `cx.now()`.
- **`view` only draws,** for exactly the width it is given. Compose with
  `Block::append`; wrap with `Block::text`.
- **`Host::perform` must not block.** Input and drawing wait for it. Start a thread
  and send messages back.
- **Results go to the scrollback.** `cx.print(report.lines(…))`, then `cx.quit()`.
  Never use `println!` while the program is drawing.
- **Something moving asks for its next frame** with `cx.frame_in(delay)`. Nothing
  redraws otherwise.
- **Styles come from the theme** (`theme.accent`, `theme.muted`, `theme.error`),
  never from a color in code. Color is never the only sign of a state.
- **An answer that destroys something** is not the first option and has no digit:
  `Choice::new(…).numbered(false)`, under a band with `Tone::Danger`.
- **Match key codes with a `_` arm.** New keys may be added.
- **Text from outside** goes through `text::safe_text` first, so it cannot send
  escape sequences to the terminal.

The [design system](design-system.md) has the reasons, and the layout of a screen.

## 4. Pick the widget

| To | Use |
| --- | --- |
| Frame a screen: band, body, keys | `widgets::screen::Screen` |
| Name the screen and its tone | `widgets::band::Band` |
| Choose from a list, with typing to filter | `widgets::filter_list::FilterList` |
| Choose from a short list, or act on the selected row with a letter | `widgets::list::List` |
| Draw a list's rows as columns | `render_with` on either list |
| Keep a list open while its rows change | `set_rows` on either list |
| Ask a question | `widgets::choice::Choice`, in a `widgets::card::Card` |
| Ask for several things at once: text, secrets, options, check boxes, numbers | `widgets::form::Form` |
| Take a long text, such as a prompt with history | `widgets::text_input::TextInput` |
| Write a paragraph | `layout::Block::text` |
| Compare many things in columns, live or printed | `widgets::table::Table` |
| Line up the parts of a list's rows | `layout::columns` |
| Show a job's progress, step by step | `widgets::steps::Steps` |
| Show that something is running | `widgets::spinner::Spinner` |
| Show how much of a job is done | `widgets::meter::Meter::progress` |
| Show how much of something is used | `widgets::meter::Meter::new` |
| Say how it ended and what to run next | `widgets::report::Report` |
| Print without running a program | `term::print` |
| Show Markdown | `markdown::render` |
| List the keys | `keys::key_line` |

See them in use with `cargo run --example showcase` in a clone of this repository;
[its source](../examples/showcase) is a larger program to copy from. For the exact
methods, run `cargo doc --open -p termui-kit`, or read the source Cargo fetched:
`cargo metadata --format-version 1` gives its path as `manifest_path`.

A form keeps its own focus. Give it every input, and read it when it is submitted:

```rust
use termui::input::Input;
use termui::widgets::Handled;
use termui::widgets::form::{Form, FormAction};

fn new_service() -> Form {
    Form::new()
        .text_field("name", "Name")
        .valid(|name| if name.is_empty() { Err("Give it a name".into()) } else { Ok(()) })
        .pick_one("region", "Region", ["Oregon", "Frankfurt"])
        .number_field("memory", "Memory (GiB)", 1..=64)
        .placeholder("Default")
        .slider("copies", "Copies", 1..=5, 2)
        .submit("Create")
}

/// The name, region, and copies, once they are all right.
fn answers(form: &mut Form, input: &Input) -> Option<(String, usize, i32)> {
    let submitted = form.handle_input(input) == Handled::Action(FormAction::Submitted);
    submitted.then(|| (form.text("name").to_owned(), form.picked("region"), form.number("copies")))
}
```

Draw it with `form.render(theme, width)` as a `Screen`'s body, and list
`form.keys()` in its keys. Esc is left to your program. `form.amount("memory")` is
the number in the memory box, or `None` when it was left empty.

Rows that come and go need a key, so that the selection stays on the same one:

```rust
use termui::widgets::filter_list::FilterList;
use termui::widgets::list::{Item, List, Row};

struct Machine {
    id: String,
    name: String,
}

fn rows(machines: &[Machine]) -> Vec<Row> {
    let row = |machine: &Machine| Row::Item(Item::new(&machine.name).key(&machine.id));
    machines.iter().map(row).collect()
}

/// The machines changed: keep the pointer on its machine, and the window still.
fn changed(list: &mut List, machines: &[Machine]) {
    list.set_rows(rows(machines));
}

/// `/` was pressed: filter the same rows, with the same one selected.
fn start_filter(list: &List) -> FilterList {
    FilterList::from(list.clone())
}
```

Keep the `List` while the filter is open, and give both of them new rows. On
`FilterAction::Chosen(row)`, call `list.select(row)` and drop the filter; on
`FilterAction::Back`, only drop it. `selected()` is an index into the rows as they
are now, so read it when a key is pressed and do not store it.

A table keeps its selection on the same row while the rows change and move. Your
program keeps the data, sorts it, and gives the table new rows whenever something
changed:

```rust
use termui::input::{Input, KeyCode, KeyModifiers};
use termui::layout::Block;
use termui::text::{Line, Span};
use termui::theme::Theme;
use termui::widgets::Handled;
use termui::widgets::table::{Column, Sort, Table, TableAction, TableRow};

struct Job {
    id: u32,
    name: String,
    running: bool,
    seconds: u64,
}

struct Jobs {
    jobs: Vec<Job>,
    table: Table,
    sort: Sort,
}

impl Jobs {
    fn new() -> Self {
        let time = Column::new("Time").right().width(8);
        let table = Table::new([Column::new("Job"), Column::new("State"), time])
            .empty("No jobs. Start one with my-cli run.");
        Self { jobs: vec![], table, sort: Sort { column: 0, descending: false } }
    }

    /// Call it with a message's news, and after a change of `sort`.
    fn show(&mut self, theme: &Theme) {
        self.jobs.sort_by(|a, b| {
            let order = match self.sort.column {
                0 => a.name.cmp(&b.name),
                1 => a.running.cmp(&b.running),
                _ => a.seconds.cmp(&b.seconds),
            };
            if self.sort.descending { order.reverse() } else { order }
        });
        self.table.set_sort(Some(self.sort));
        self.table.set_rows(self.jobs.iter().map(|job| {
            let state = if job.running {
                Span::styled("● running", theme.success.clone())
            } else {
                Span::styled("✓ done", theme.muted.clone())
            };
            let time = format!("{}s", job.seconds);
            // The key says which job it is. Without one, the first cell does.
            TableRow::new([job.name.clone().into(), Line::from(state), time.into()])
                .key(job.id.to_string())
        }));
    }

    /// The id of a job to stop. `rows` is the height given to `view`.
    fn input(&mut self, input: &Input, theme: &Theme, rows: u16) -> Option<u32> {
        match (self.table.handle_input(input, rows.into()), input) {
            // Enter on a row. Its index is the job's, as they are in the same order.
            (Handled::Action(TableAction::Chosen(row)), _) => return Some(self.jobs[row].id),
            // A click on a title, when `Model::mouse` turns the mouse on.
            (Handled::Action(TableAction::Sort(sort)), _) => self.sort = sort,
            // The table has no use for letters, so they are yours.
            (Handled::Ignored, Input::Key(key)) if key.is(KeyCode::Char('x'), KeyModifiers::NONE) => {
                return self.table.selected().map(|row| self.jobs[row].id);
            }
            (Handled::Ignored, Input::Key(key)) if key.is(KeyCode::Char('s'), KeyModifiers::NONE) => {
                self.sort.column = (self.sort.column + 1) % 3;
            }
            _ => return None,
        }
        self.show(theme);
        None
    }

    fn view(&self, theme: &Theme, width: u16, rows: u16) -> Block {
        self.table.render(theme, width, rows)
    }
}
```

Draw it as a `Screen`'s body with `rows` as `size.height.saturating_sub(5)`: the band,
the keys, and the space around them take the rest. In `update`, the same size is
`cx.size()`. The thread that `Host::perform` starts sends the news as a `Msg`; put it
in `jobs` and call `show`.

## 5. Output that is not a screen

`run_on(io::stdin(), io::stderr(), …)` draws on standard error, so standard output
stays clean for a result another program reads. `run` draws on standard output.
Both return an error when they are not on a terminal, so check first and print
plain text instead:

```rust
use std::io::{self, IsTerminal};

/// True when a person can see the screen and answer it.
fn interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}
```

A command that only reports needs no running program. `term::print` styles the
lines on a terminal and writes plain text into a pipe or a file:

```rust,no_run
use termui::term::{detect_colors, print};
use termui::theme::ThemeSet;
use termui::widgets::report::Report;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let colors = detect_colors();
    let theme = ThemeSet::builtin().spec("graphite")?.theme(colors)?;
    let report = Report::failed("Could not reach the server")
        .why("connection refused")
        .next("my-cli status");
    print(std::io::stderr(), colors.depth, |width| report.lines(&theme, width))?;
    Ok(())
}
```

A table prints the same way, with every row and no selection:
`print(std::io::stdout(), colors.depth, |width| table.lines(&theme, width))`. Where
the terminal is too narrow for its columns, each row becomes a few lines, and nothing
is lost.

## 6. Test it without a terminal

`testing::Driver` runs a model on an emulated terminal with virtual time. Press
keys, read the effects, and send the messages the host would have sent.

```rust,ignore
let mut driver = Driver::new(model, Size::new(60, 20));
driver.type_text("krn");
driver.key(KeyCode::Enter, KeyModifiers::NONE);
assert_eq!(driver.take_effects(), [Effect::Delete(3)]);
```

`driver.advance(time)` moves the clock, and `driver.click("Save")` clicks what the
screen shows.

Test each screen's keys and effects, and draw it at a narrow width such as 40.
Then run the program once in a real terminal, and once with `NO_COLOR=1`.
