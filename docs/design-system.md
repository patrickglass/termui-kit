# Design system

The shared look for command-line programs built on termui: quiet grey surfaces,
color only where it means something, and the same few parts on every screen. The
pictures are drawn by the widgets themselves (`make figures`).

## A screen

Every screen stacks the same way: **band, body, keys**.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="images/screen-light.svg">
  <img alt="Three slash bands in grey, amber, and red, a grouped list with one row selected, and a line of keys" src="images/screen-dark.svg">
</picture>

- **Band.** The command on the left, where it runs on the right. Its tone is the
  first warning: the app's own color for routine work, amber for work that
  interrupts something, red for work that destroys something.
- **Body.** One question, list, form, or piece of work. A screen that needs two
  is two screens.
- **Keys.** Only the keys that work right now, most useful first. ↑↓ moves,
  Enter goes forward, Esc goes back, and typing filters.

`widgets::screen::Screen` draws this frame. When the terminal is short, the body
scrolls to the keyboard, and the band and keys stay.

Screens are inline. The live area redraws in place at the bottom of the normal
terminal. Finished results print above it and stay in the scrollback, so native
scrolling and text selection keep working. Do not take over the screen or clear
the scrollback. The mouse is off unless the person turns it on (`Model::mouse`),
since it stops both of those.

## Feedback

<picture>
  <source media="(prefers-color-scheme: light)" srcset="images/feedback-light.svg">
  <img alt="Running and failed steps with times, two meters, a receipt, and a failure" src="images/feedback-dark.svg">
</picture>

- **Steps** show what finished and how long it took, what is running, and what
  is left. Never go quiet during long work.
- **Meters** say the amount in words beside the bar. A level, such as memory in
  use, warns above 85%; progress (`Meter::progress`) never does.
- **Reports** are what stays in the scrollback. Say what happened, then the next
  command to run. A failure also says why, as far as the program knows.

## Lists

- A letter either acts on the selected row or filters. Where letters act, such as
  `s` to start a machine, `/` starts the filter (`FilterList::from(list)`), and
  Esc goes back to the list as it was.
- A row that changes keeps its place. The pointer follows the row it is on, never
  the line it is on, so that Enter acts on what the person chose. The rows on the
  screen stay still while others come and go (`set_rows`).
- A row that can't be chosen right now is muted, and stays in the list.

## Questions

<picture>
  <source media="(prefers-color-scheme: light)" srcset="images/questions-light.svg">
  <img alt="Choices in boxes, one with a muted note after an answer, a form with an error, a grid, and tabs" src="images/questions-dark.svg">
</picture>

- When an answer destroys something, put the safe answer first and turn numbers
  off (`Choice::numbered(false)`), so neither a second Enter nor one stray digit
  can give it.
- Name what will happen in the answer itself: "Delete machine and disk", not
  "Yes".
- What an answer costs can follow it in a few muted words (`Choice::note`): "Power
  it off  unsaved work is lost". The answer must make sense without them. Give a
  warning that everyone has to read its own line above the answers.
- A form is one column, in the order people think about it. Say what is wrong
  under the field, in words that say what to type.
- Ask for a whole number in a number box, where the arrows step and typing makes
  big jumps. Use a slider only for a short range where the exact value matters less.
- The control with the keyboard is unmistakable: a button is filled, a field's
  border and label take the accent.

## Tables

<picture>
  <source media="(prefers-color-scheme: light)" srcset="images/tables-light.svg">
  <img alt="Machines sorted by memory with one selected and one disabled, and a longer table scrolled under its titles" src="images/tables-dark.svg">
</picture>

Use a table to compare the same facts about many things. For one fact beside a
name, use a list.

- **Columns.** Put the name first, then what people decide by. Text goes left and
  numbers go right. Rank the columns (`Column::rank`): when space runs out, long
  text is cut to 12 cells (24 for the name), then whole columns drop from the least
  important. The most important, the name, never does.
- **Rows.** The pointer and the fill mark the selected row, and only its name takes
  the accent. A state has its mark and its word: `● running`. A row that cannot be
  used now is muted.
- **Live rows.** The selection follows its row, not its place, and stays on a row
  that becomes disabled. Give a value that keeps changing a fixed width.
- **Sorting.** `↑` is least first and `↓` is greatest first. Give sorting a key too,
  since the mouse is off by default.
- **No rows.** Say that there are none, and how to get one.
- **Printed.** No pointer, every row, and nothing cut: long cells wrap, and a table
  too wide for the terminal becomes one part for each row.

## Content

<picture>
  <source media="(prefers-color-scheme: light)" srcset="images/content-light.svg">
  <img alt="Markdown, a card, buttons, check boxes, sliders, form fields, and number boxes" src="images/content-dark.svg">
</picture>

Use space and alignment before boxes. A border holds one question, one form
field, or the details of one thing.

## Roles

Widgets and apps name a role, never a color.

| Role | Use | `graphite`, dark / light | 16 colors |
| --- | --- | --- | --- |
| `accent` | Selection, focus, titles | Bold | Bold |
| `muted` | Hints, facts, placeholders | `#8b8b93` / `#67676e` | Bright black |
| `border` | Boxes and rules | `#5a5a65` / `#a9a9b3` | Bright black |
| `selected` | Fill behind the chosen row | `#25252b` / `#e6e6eb` | None; the pointer marks it |
| `success` | Running, done | `#4cc38a` / `#156a41` | Green |
| `warning` | In progress, needs attention | `#f2c14e` / `#8a5200` | Yellow |
| `error` | Failed, destructive | `#f2555a` / `#c8232f` | Red |
| `code` | Commands and code | `#3dc1c1` / `#0a6c6c` | Cyan |
| `matched` | Letters a filter matched | Bold, underlined | Bold, underlined |
| `diff-added`, `diff-removed` | Diff lines | As `success`, `error` | Green, red |
| `diff-added-word`, `diff-removed-word` | Changed words, as a fill | `#1d4a35`, `#5a2226` / `#bfe5cf`, `#f6c9cc` | Green, red |

Three fades color the band: `band`, `band-warning`, and `band-danger`.

An app has one color of its own, set with `brand = "#ff7a45"` in its theme file. It
colors `band`, meters, and hand-over arrows, and it becomes `accent`: titles,
focus, the chosen row, and keys. It is moved toward white or black until it reads
at 4.5:1. Never use it for a state: how a step or a report ended is bold text
beside a colored mark.

Two themes ship. `graphite` is the one to extend. `default` uses only the
terminal's own colors for text, for apps that should follow the user's terminal
theme exactly.

## Color depth

A theme resolves once for a terminal, and every screen must read at each level.

| Terminal | What it shows |
| --- | --- |
| 24-bit | Colors as written; fades blend cell by cell |
| 256 colors | The nearest palette entry; fades become steps |
| 16 colors | The slot the theme chose, so the user's terminal theme recolors it; fades are flat |
| `NO_COLOR` or `TERM=dumb` | No color. Bold, underline, and reverse stay |
| Light background | The light values. The background comes from `COLORFGBG`, and is dark when that is not set |

<img alt="The feedback parts without color: every state still has its own mark" src="images/feedback-no-color.svg">

## Glyphs

State has a shape before it has a color, so screens read in grayscale.

| Glyph | Name | Means |
| --- | --- | --- |
| `❯` | `pointer` | The selected row |
| `●` | `bullet` | One item among several |
| `○` | `pending` | Not started |
| `✻ ✶ ✷ ✸` | `spinner` | Working; one frame every 250 ms |
| `✓` | `check` | Finished, passed |
| `✗` | `cross` | Failed |
| `·` | `separator` | Between facts on one line |
| `▴ ▾` | `step-up`, `step-down` | Make a number larger or smaller |
| `─` | `rule` | Between sections |
| `╭ ╮ ╰ ╯` | `border` | Boxes: `rounded`, `square`, `heavy`, `double`, or `ascii` |

Reports add `!` for stopped early and `→` for handed over to another program.
`›` marks a row that opens a submenu.

## Width, text, and motion

- Lay out for an exact width. A block's height is its line count, so measuring
  and drawing cannot disagree. Every widget fits every width from 1 to 140.
- When space runs out, drop whole things in order of use: the band's place, then
  keys from the right (the last, the way out, stays), then columns. Cut live rows with `…`; wrap anything that
  stays in the scrollback.
- Measure with `text::width`, never `str::len`. CJK, emoji, and combining marks
  must not shift a row.
- Draw only when something changed. Animate only while work runs.
- When output is piped, draw nothing and ask nothing. Print plain text to
  standard output, and draw screens on standard error with `runtime::run_on`.

## Words

- Say what happened and what to do next, in the user's terms.
- Name the thing: "Deleted kernel-bisect", not "Operation complete".
- Use sentence case, and no exclamation marks.
