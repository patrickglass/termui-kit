# Changelog

Before 1.0, a new minor version may break an app; a patch version does not.

## Unreleased

- **Windows 10 and later.** The same programs run in a Windows console. Where macOS and
  Linux take a file descriptor, such as in `run_on`, Windows takes a handle.
- **`Model::init`** asks for the first work, such as loading data, before any key is
  pressed. `run_on`, `Program::new`, and the test driver call it once, before the
  first frame. Its default does nothing.
- **A number field.** `Form::number_field` adds a box for a whole number that takes
  only digits. Up and Down, or a click on its arrows, step it, and `Form::step` sets
  how far. Read it with `Form::amount`. Outside a form, use `widgets::number::NumberInput`.
  The arrows are two new core glyphs, `step-up` and `step-down`.

## 0.1.0 (2026-12-21)

The first release.

- **A look:** the `graphite` theme for dark and light backgrounds, 24-bit, 256, and
  16 colors, and `NO_COLOR`. One `brand` color makes it your app's own.
- **Widgets:** screens, forms, tables, lists, filter lists, questions, pickers, grids,
  tabs, text input, steps, meters, and reports.
- **Text:** styled text measured by grapheme, wrapping, panels, and Markdown.
- **A runtime:** a model that takes events and returns effects, drawn in place in the
  normal terminal, which is restored on exit and on panic.
- **Tests without a terminal:** a driver that presses keys, clicks, and moves time.
- **Ways in:** an interactive showcase, and a guide to starting a command-line program.
