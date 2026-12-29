# Working on termui-kit

Run `make ci` before a change is done. It covers formatting, Clippy, tests, and
the figures in `docs/images`.

- **Stay general.** termui depends on no app. A widget, a layout helper, or a
  theme role belongs here; anything about one program's subject belongs there.
- **Theme roles, not colors.** Read
  [docs/design-system.md](docs/design-system.md) before changing how anything
  looks. A new role or core glyph goes in `themes/default.toml` and
  `ThemeSpec::default_spec`, which a test keeps equal, and in that page.
- **A widget** has its own state, a `handle` that returns `Handled`, and a
  `render` into a `Block` for an exact width. Add it to `widgets::samples`, which
  checks that it fits every width from 1 to 140 and shows it in the gallery.
- **No terminal I/O outside `term` and `runtime::run_on`.** Pass time in; do not read a
  clock.
- **Tests** assert on rows, styles, hits, and effects. No stored snapshots, and
  no sleeps.
- **No `unsafe`** where there is a safe way, and none outside
  `term/windows_console.rs`, which says what to check in it. No new dependency
  without a reason in the pull request.

## Ask before anything is public

This repository is public. Work locally, then stop and ask the maintainer before you:

- push a commit or a branch, or open or merge a pull request
- create, move, or delete a tag, or publish a release
- rewrite history that has been pushed

A request to build or fix something is not approval to publish it. A request to land
it is, for that work only. When you ask, say what would become public, which checks
passed, and what you did not check.

## Releases

A release is the maintainer's decision. Do not change the version as part of other
work, however large it is.

- Until a release, add changes that an app would notice under `## Unreleased` at the
  top of `CHANGELOG.md`, and mark the ones that break an app. If you change something
  that is not released yet, edit its entry instead of adding one.
- When the maintainer asks for a release, set the version in `Cargo.toml`,
  `Cargo.lock`, the README, and `docs/start-a-cli.md` (a test compares them), and turn
  `## Unreleased` into `## X.Y.Z (date)`. Tag it `vX.Y.Z` after hosted CI passes on
  that commit.
- Never reuse or move the tag of a release. Apps pin it.

## What belongs in the repository

Only what helps someone use or change the library. Plans, gap lists, and notes about
the apps that use it stay out, and so do those apps' names. Report a missing feature
to the maintainer. Before you ask to publish, read the whole diff as a new user would.
