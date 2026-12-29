use std::time::Duration;

use termui::input::{KeyCode, KeyModifiers};
use termui::layout::Size;
use termui::runtime::{Event, Model};
use termui::testing::Driver;
use termui::theme::{Background, ColorDepth, Colors, Rgb};

use super::look::Look;
use super::{App, Effect, Msg};

const DARK: Colors = Colors {
    depth: ColorDepth::TrueColor,
    background: Background::Dark,
};

fn driver_at(width: u16, colors: Colors) -> Driver<App> {
    Driver::new(App::new(colors), Size::new(width, 24))
}

fn driver() -> Driver<App> {
    driver_at(80, DARK)
}

fn press(driver: &mut Driver<App>, code: KeyCode) {
    driver.key(code, KeyModifiers::NONE);
}

fn ctrl(driver: &mut Driver<App>, letter: char) {
    driver.key(KeyCode::Char(letter), KeyModifiers::CONTROL);
}

fn screen(driver: &Driver<App>) -> String {
    driver.screen().join("\n")
}

/// Open the menu's section number `section` from the opening screen.
fn open(driver: &mut Driver<App>, section: usize) {
    for _ in 0..section {
        press(driver, KeyCode::Down);
    }
    press(driver, KeyCode::Enter);
}

/// Open the parts at page `page`. The grid keeps some of the →s, so the pages
/// after it are reached from the other end.
fn open_part(driver: &mut Driver<App>, page: usize) {
    open(driver, 3);
    let (key, presses) = if page > 5 {
        (KeyCode::Left, 8 - page)
    } else {
        (KeyCode::Right, page)
    };
    for _ in 0..presses {
        press(driver, key);
    }
}

/// Go to the form for the orders database, the flow's second screen.
fn open_form(driver: &mut Driver<App>) {
    open(driver, 1);
    driver.type_text("ordr");
    press(driver, KeyCode::Enter);
}

/// Press the form's button and wait until the question takes keys.
fn open_question(driver: &mut Driver<App>) {
    open_form(driver);
    press(driver, KeyCode::BackTab);
    press(driver, KeyCode::Enter);
    driver.advance(Duration::from_millis(500));
}

fn start_restore(driver: &mut Driver<App>) {
    open_question(driver);
    press(driver, KeyCode::Down);
    press(driver, KeyCode::Enter);
}

/// Every place a visitor can be, by name.
fn everywhere(width: u16, colors: Colors) -> Vec<(String, Driver<App>)> {
    let at = |name: &str, go: &dyn Fn(&mut Driver<App>)| {
        let mut driver = driver_at(width, colors);
        go(&mut driver);
        (name.to_owned(), driver)
    };
    let mut all = vec![
        at("home", &|_| {}),
        at("difference: before", &|d| open(d, 0)),
        at("difference: after", &|d| {
            open(d, 0);
            press(d, KeyCode::Right);
        }),
        at("restore: pick", &|d| open(d, 1)),
        at("restore: form", &open_form),
        at("restore: question", &open_question),
        at("restore: working", &|d| {
            start_restore(d);
            d.send(Event::App(Msg::Copied {
                run: 1,
                percent: 60,
            }));
        }),
        at("restore: done", &|d| {
            start_restore(d);
            d.send(Event::App(Msg::Copied {
                run: 1,
                percent: 100,
            }));
        }),
        at("yours", &|d| open(d, 2)),
        at("yours: file", &|d| {
            open(d, 2);
            press(d, KeyCode::BackTab);
            press(d, KeyCode::Enter);
        }),
    ];
    for page in 0..8 {
        all.push(at(&format!("parts: {page}"), &|d| {
            open_part(d, page);
            if page == 6 {
                d.advance(Duration::from_secs(6));
            }
        }));
    }
    all
}

#[test]
fn the_opening_screen_leads_to_every_section_and_esc_leads_back() {
    let sections = [
        "See the difference",
        "Try a real one",
        "Make it yours",
        "Browse the parts",
    ];
    for (index, section) in sections.iter().enumerate() {
        let mut driver = driver();
        let home = screen(&driver);
        assert!(home.contains(section), "{home}");
        open(&mut driver, index);
        assert_ne!(screen(&driver), home, "{section}");
        press(&mut driver, KeyCode::Esc);
        assert!(screen(&driver).contains("Browse the parts"), "{section}");
        assert!(!driver.quitting());
    }
}

#[test]
fn ctrl_c_quits_from_everywhere_and_esc_always_gets_out() {
    for (name, mut driver) in everywhere(80, DARK) {
        ctrl(&mut driver, 'c');
        assert!(driver.quitting(), "{name}");
    }
    for (name, mut driver) in everywhere(80, DARK) {
        for _ in 0..4 {
            press(&mut driver, KeyCode::Esc);
        }
        assert!(driver.quitting(), "{name}");
    }
}

#[test]
fn a_first_visit_sits_still() {
    assert!(!driver().next_frame());
}

#[test]
fn the_look_changes_in_place_on_any_screen() {
    for (name, mut driver) in everywhere(80, DARK) {
        assert!(screen(&driver).contains("ctrl+t graphite"), "{name}");
        ctrl(&mut driver, 't');
        assert!(!screen(&driver).contains("ctrl+t graphite"), "{name}");
        ctrl(&mut driver, 'r');
        assert!(screen(&driver).contains("ctrl+r ember"), "{name}");
        ctrl(&mut driver, 'l');
        assert!(screen(&driver).contains("ctrl+l light"), "{name}");
        ctrl(&mut driver, 'd');
        assert!(screen(&driver).contains("ctrl+d 256-color"), "{name}");
    }
}

/// What the driver wrote for one more look at the screen after `keys`.
fn redraw_after(keys: &str) -> String {
    let mut driver = driver();
    for key in keys.chars() {
        ctrl(&mut driver, key);
    }
    let before = driver.written().len();
    open(&mut driver, 1);
    String::from_utf8_lossy(&driver.written()[before..]).into_owned()
}

#[test]
fn a_lower_depth_is_what_the_terminal_is_sent() {
    assert!(redraw_after("").contains("38;2;"));
    let palette = redraw_after("d");
    assert!(palette.contains("38;5;") && !palette.contains("38;2;"));
    let sixteen = redraw_after("dd");
    assert!(!sixteen.contains("38;5;") && !sixteen.contains("38;2;"));
    assert!(sixteen.contains("[32m"), "{sixteen}");
    let none = redraw_after("ddd");
    for color in ["38;", "48;", "[32m", "[31m", "[33m", "[90m", ";90m"] {
        assert!(!none.contains(color), "{color}");
    }
}

#[test]
fn light_is_painted_on_a_dark_terminal() {
    assert!(!redraw_after("").contains("48;2;250;250;250"));
    assert!(redraw_after("l").contains("48;2;250;250;250"));
}

#[test]
fn a_terminal_without_color_is_never_offered_any() {
    let none = Colors {
        depth: ColorDepth::NoColor,
        background: Background::Dark,
    };
    let mut driver = driver_at(80, none);
    for _ in 0..4 {
        assert!(screen(&driver).contains("ctrl+d no color"));
        ctrl(&mut driver, 'd');
    }
}

#[test]
fn a_typed_brand_color_restyles_the_band_and_leaves_with_you() {
    let mut driver = driver();
    open(&mut driver, 2);
    press(&mut driver, KeyCode::Tab);
    press(&mut driver, KeyCode::Tab);
    ctrl(&mut driver, 'u');
    driver.type_text("#12");
    assert!(
        screen(&driver).contains("✗ Six hex digits"),
        "{}",
        screen(&driver)
    );
    driver.type_text("ab56");
    assert!(!screen(&driver).contains("✗ Six hex digits"));
    let sent = String::from_utf8_lossy(driver.written()).into_owned();
    assert!(sent.contains("38;2;18;171;86"));
    ctrl(&mut driver, 'c');
    driver.finish(&[]).unwrap();
    let left = driver.terminal_text();
    assert!(left.contains("#12ab56"), "{left}");
}

#[test]
fn every_theme_file_shown_is_one_the_library_reads() {
    let mut look = Look::new(DARK);
    for theme in 0..Look::THEMES.len() {
        look.theme = theme;
        for brand in [Rgb(0, 0, 0), Rgb(255, 255, 255), Rgb(200, 100, 20)] {
            look.brand = brand;
            look.resolve()
                .unwrap_or_else(|error| panic!("{error}\n{}", look.toml()));
        }
    }
}

#[test]
fn the_flow_restores_only_after_a_deliberate_answer() {
    let mut driver = driver();
    open_form(&mut driver);
    press(&mut driver, KeyCode::BackTab);
    press(&mut driver, KeyCode::Enter);
    // Held or repeated Enter: the question ignores it, then answers safely.
    press(&mut driver, KeyCode::Enter);
    assert!(
        screen(&driver).contains("Replace orders"),
        "{}",
        screen(&driver)
    );
    driver.advance(Duration::from_millis(500));
    press(&mut driver, KeyCode::Enter);
    assert!(driver.take_effects().is_empty());
    assert!(!screen(&driver).contains("Replace orders"));
}

#[test]
fn a_restore_shows_progress_and_leaves_its_report_in_the_scrollback() {
    let mut driver = driver();
    start_restore(&mut driver);
    assert_eq!(driver.take_effects(), [Effect::Restore { run: 1 }]);
    driver.send(Event::App(Msg::Copied {
        run: 1,
        percent: 50,
    }));
    let half = screen(&driver);
    assert!(half.contains("4.2 of 8.4 GiB"), "{half}");
    // News of an earlier run changes nothing.
    driver.send(Event::App(Msg::Copied {
        run: 0,
        percent: 100,
    }));
    assert!(screen(&driver).contains("4.2 of 8.4 GiB"));
    driver.send(Event::App(Msg::Copied {
        run: 1,
        percent: 100,
    }));
    assert!(screen(&driver).contains("✓ Restored orders"));
    ctrl(&mut driver, 'c');
    driver.finish(&[]).unwrap();
    let left = driver.terminal_text();
    assert!(left.contains("✓ Restored orders · 8.4 GiB"), "{left}");
    assert!(!left.contains("ctrl+t"), "the live area is gone: {left}");
}

#[test]
fn leaving_a_running_restore_says_so() {
    let mut driver = driver();
    start_restore(&mut driver);
    ctrl(&mut driver, 'c');
    driver.finish(&[]).unwrap();
    assert!(driver.terminal_text().contains("! Stopped watching orders"));
}

#[test]
fn the_form_controls_answer_the_keyboard() {
    let mut driver = driver();
    open_form(&mut driver);
    driver.type_text("Bad migration");
    press(&mut driver, KeyCode::Tab);
    press(&mut driver, KeyCode::Right);
    press(&mut driver, KeyCode::Char(' '));
    press(&mut driver, KeyCode::Tab);
    press(&mut driver, KeyCode::Char(' '));
    press(&mut driver, KeyCode::Tab);
    press(&mut driver, KeyCode::Right);
    let form = screen(&driver);
    assert!(form.contains("Bad migration"), "{form}");
    assert!(form.contains("[ ] Keep a copy"), "{form}");
    assert!(form.contains(" 5"), "{form}");
    press(&mut driver, KeyCode::Tab);
    press(&mut driver, KeyCode::Enter);
    assert!(screen(&driver).contains("yesterday"), "{}", screen(&driver));
}

/// The row with the pointer, without its first two cells.
fn pointed(driver: &Driver<App>) -> String {
    let rows = driver.screen();
    let row = rows.iter().find_map(|row| row.strip_prefix("❯ "));
    row.unwrap_or_else(|| panic!("{}", screen(driver)))
        .to_owned()
}

#[test]
fn the_table_keeps_its_selection_while_the_rows_change_and_sort() {
    for width in [40, 80] {
        let mut driver = driver_at(width, DARK);
        open_part(&mut driver, 2);
        for _ in 0..4 {
            press(&mut driver, KeyCode::Down);
        }
        let name = pointed(&driver).split(' ').next().unwrap().to_owned();
        let mut places = Vec::new();
        let mut rows = Vec::new();
        press(&mut driver, KeyCode::Char('s'));
        assert!(screen(&driver).contains("↓ CPU"), "{}", screen(&driver));
        for _ in 0..8 {
            driver.advance(Duration::from_secs(1));
            let row = pointed(&driver);
            assert!(row.starts_with(&name), "{name}\n{}", screen(&driver));
            let place = driver.screen().iter().position(|row| row.starts_with('❯'));
            places.push(place);
            rows.push(row);
        }
        places.dedup();
        rows.dedup();
        assert!(places.len() > 1, "it moved with its row");
        assert!(rows.len() > 1, "its numbers changed");
    }
}

#[test]
fn a_letter_acts_on_the_selected_row_of_the_table() {
    let mut driver = driver_at(40, DARK);
    open_part(&mut driver, 2);
    press(&mut driver, KeyCode::Down);
    let before = pointed(&driver);
    assert!(before.contains("● running"), "{before}");
    press(&mut driver, KeyCode::Char('x'));
    let after = pointed(&driver);
    assert!(after.contains("○ stopped"), "{after}");
    assert_eq!(before.split(' ').next(), after.split(' ').next());
    press(&mut driver, KeyCode::Char('x'));
    assert!(pointed(&driver).contains("● running"));
    press(&mut driver, KeyCode::Enter);
    let name = before.split(' ').next().unwrap();
    assert!(screen(&driver).contains(&format!("You chose “{name}”")));
}

#[test]
fn a_click_on_a_title_sorts_the_table_and_another_turns_it_around() {
    let mut driver = driver();
    open_part(&mut driver, 2);
    ctrl(&mut driver, 'o');
    driver.click("Memory");
    assert!(screen(&driver).contains("↑ Memory"), "{}", screen(&driver));
    driver.click("Memory");
    assert!(screen(&driver).contains("↓ Memory"), "{}", screen(&driver));
}

#[test]
fn a_narrow_table_drops_columns_and_cuts_no_cell() {
    let mut driver = driver_at(40, DARK);
    open_part(&mut driver, 2);
    let rows = driver.screen();
    let shown = rows.join("\n");
    let header = rows.iter().find(|row| row.contains("Name ↑"));
    let header = header.unwrap_or_else(|| panic!("{shown}"));
    assert!(
        header.contains("State") && header.contains("CPU"),
        "{shown}"
    );
    assert!(!header.contains("Region"), "{shown}");
    assert!(!shown.contains('…'), "{shown}");
}

#[test]
fn markdown_streams_in_and_then_rests() {
    let mut driver = driver();
    open_part(&mut driver, 6);
    let early = screen(&driver);
    driver.advance(Duration::from_secs(6));
    assert_ne!(screen(&driver), early);
    assert!(!driver.next_frame(), "nothing moves once it is written");
}

/// Click through a visit. The live area is at the top of a new terminal, so
/// each click must find the row it is really on.
#[test]
fn a_restore_can_be_started_with_the_mouse_alone() {
    let mut driver = driver();
    ctrl(&mut driver, 'o');
    assert!(screen(&driver).contains("mouse on"));
    driver.click("Try a real one");
    driver.click("payments");
    driver.click("yesterday");
    driver.click("Keep a copy");
    driver.click("Restore…");
    driver.advance(Duration::from_millis(500));
    driver.click("Replace payments with data from yesterday");
    assert_eq!(driver.take_effects(), [Effect::Restore { run: 1 }]);
    assert!(!screen(&driver).contains("Save the current data"));
}

#[test]
fn a_form_page_keeps_the_keys_its_fields_use() {
    let mut driver = driver();
    open(&mut driver, 3);
    for _ in 0..4 {
        press(&mut driver, KeyCode::Right);
    }
    assert!(screen(&driver).contains("←→ page"));
    press(&mut driver, KeyCode::Tab);
    driver.type_text("web");
    assert!(!screen(&driver).contains("←→ page"));
    assert!(screen(&driver).contains("web"));
    press(&mut driver, KeyCode::BackTab);
    press(&mut driver, KeyCode::Right);
    assert!(screen(&driver).contains("What each plan costs"));
    // The grid moves first, then ←→ at its edge turn the page.
    for _ in 0..2 {
        press(&mut driver, KeyCode::Right);
    }
    assert!(screen(&driver).contains("Small in Tokyo"));
    press(&mut driver, KeyCode::Right);
    assert!(!screen(&driver).contains("What each plan costs"));
}

/// Lines are cut to fit without a word, so width alone proves nothing: also
/// check that each screen still shows its whole band and its last-resort key.
fn every_screen_fits_and_still_says_how_to_leave(depth: ColorDepth) {
    let colors = Colors {
        depth,
        background: Background::Dark,
    };
    for width in [40, 80, 140] {
        for (name, driver) in everywhere(width, colors) {
            let view = driver.model().view(Size::new(width, 24));
            assert!(view.height() <= 23, "{name} at {width}: {}", view.height());
            assert!(view.lines().iter().all(|line| line.width() <= width.into()));
            let shown = screen(&driver);
            assert!(
                shown.starts_with("termui-kit"),
                "{name} at {width}\n{shown}"
            );
            assert!(shown.contains("esc "), "{name} at {width}\n{shown}");
        }
    }
}

#[test]
fn every_screen_fits_in_24_bit_color() {
    every_screen_fits_and_still_says_how_to_leave(ColorDepth::TrueColor);
}

#[test]
fn every_screen_fits_in_256_colors() {
    every_screen_fits_and_still_says_how_to_leave(ColorDepth::Ansi256);
}

#[test]
fn every_screen_fits_in_16_colors() {
    every_screen_fits_and_still_says_how_to_leave(ColorDepth::Ansi16);
}

#[test]
fn every_screen_fits_without_color() {
    every_screen_fits_and_still_says_how_to_leave(ColorDepth::NoColor);
}

#[test]
fn what_is_left_behind_is_on_the_screen_not_scrolled_away() {
    let mut driver = driver();
    start_restore(&mut driver);
    driver.send(Event::App(Msg::Copied {
        run: 1,
        percent: 100,
    }));
    ctrl(&mut driver, 'c');
    driver.finish(&[]).unwrap();
    assert!(
        screen(&driver).contains("✓ Restored orders"),
        "{}",
        screen(&driver)
    );
}

#[test]
fn nothing_important_is_cut_at_40_columns() {
    let ends = [
        ("difference: before", "press →."),
        ("difference: after", "what to do."),
        ("restore: form", "Restore…"),
        ("restore: question", "an hour ago"),
        ("restore: done", "when you quit."),
        ("yours: file", "brand = \"#6c9eff\""),
    ];
    let mut colors = everywhere(40, DARK);
    for (name, driver) in &mut colors {
        if name == "yours: file" {
            press(driver, KeyCode::Esc);
            ctrl(driver, 't');
            press(driver, KeyCode::Enter);
            // In ASCII, and the bottom of the dialog is there too.
            let edges = driver.screen();
            let edges = edges.iter().filter(|row| row.trim().starts_with("+--"));
            assert_eq!(edges.count(), 1, "{}", screen(driver));
        }
        let shown = screen(driver).replace("\n", " ");
        for (_, end) in ends.iter().filter(|(at, _)| at == name) {
            assert!(shown.contains(end), "{name}\n{}", screen(driver));
        }
    }
}

/// The form is taller than a narrow terminal, so it scrolls to the keyboard.
#[test]
fn a_tall_form_follows_the_keyboard_at_40_columns() {
    let mut driver = driver_at(40, DARK);
    open(&mut driver, 2);
    for shown in [
        "graphite", "ocean", "#6c9eff", "light", "no color", "Show my",
    ] {
        assert!(screen(&driver).contains(shown), "{}", screen(&driver));
        press(&mut driver, KeyCode::Tab);
    }
}

/// The program on a real terminal device.
#[cfg(unix)]
mod device {
    use std::os::fd::OwnedFd;

    use termui::render::Inline;
    use termui::runtime::run_on;

    use super::*;
    use crate::Pretend;
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::fs::{Mode, OFlags};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};

    /// A terminal device with an emulator on the other end, which answers what a
    /// terminal is asked.
    struct RealTerminal {
        controller: OwnedFd,
        emulator: vt100::Parser,
        raw: Vec<u8>,
    }

    impl RealTerminal {
        fn open(cols: u16, rows: u16) -> (Self, OwnedFd) {
            let controller = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
            grantpt(&controller).unwrap();
            unlockpt(&controller).unwrap();
            let name = ptsname(&controller, Vec::new()).unwrap();
            let flags = OFlags::RDWR | OFlags::NOCTTY;
            let device = rustix::fs::open(name.as_c_str(), flags, Mode::empty()).unwrap();
            let size = Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            tcsetwinsize(&device, size).unwrap();
            let terminal = Self {
                controller,
                emulator: vt100::Parser::new(
                    rows.try_into().unwrap(),
                    cols.try_into().unwrap(),
                    100,
                ),
                raw: Vec::new(),
            };
            (terminal, device)
        }

        fn send(&self, keys: &str) {
            rustix::io::write(&self.controller, keys.as_bytes()).unwrap();
        }

        fn rows(&self) -> Vec<String> {
            self.emulator.screen().rows(0, u16::MAX).collect()
        }

        /// Read until `done`, and fail with the screen when nothing comes for 10 s.
        fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let mut buffer = [0_u8; 4096];
            while !done(self) {
                let mut ready = [PollFd::new(&self.controller, PollFlags::IN)];
                let limit = Timespec {
                    tv_sec: 10,
                    tv_nsec: 0,
                };
                let events = poll(&mut ready, Some(&limit)).unwrap();
                assert!(events > 0, "waited for {what}:\n{}", self.rows().join("\n"));
                let read = rustix::io::read(&self.controller, &mut buffer).unwrap();
                self.emulator.process(&buffer[..read]);
                self.raw.extend_from_slice(&buffer[..read]);
                if buffer[..read].windows(4).any(|bytes| bytes == b"\x1b[6n") {
                    let row = self.emulator.screen().cursor_position().0 + 1;
                    self.send(&format!("\x1b[{row};1R"));
                }
            }
        }

        fn wait_for(&mut self, text: &str) {
            self.wait(text, |term| {
                term.rows().iter().any(|row| row.contains(text))
            });
        }
    }

    /// The program as `main` runs it, on a real terminal device: it starts at the
    /// top of a taller screen, finds a click there, and leaves the look, the way
    /// on, and the terminal as it was.
    #[test]
    fn a_visit_on_a_real_terminal_leaves_it_as_it_was() {
        let (mut terminal, device) = RealTerminal::open(80, 40);
        let modes = |device: &OwnedFd| {
            let state = tcgetattr(device).unwrap();
            // macOS marks typed input as pending after raw mode, whoever used it.
            let local = state.local_modes - LocalModes::PENDIN;
            (local, state.input_modes, state.output_modes)
        };
        let before = modes(&device);
        let program = std::thread::spawn({
            let device = device.try_clone().unwrap();
            move || {
                let renderer = Inline::new(ColorDepth::TrueColor).with_cursor(true);
                run_on(&device, &device, App::new(DARK), renderer, &mut Pretend).unwrap();
            }
        });
        terminal.wait_for("esc quit");
        terminal.send("\x0f"); // ctrl+o
        terminal.wait_for("mouse on");
        let rows = terminal.rows();
        let row = rows.iter().position(|row| row.contains("Make it yours"));
        let row = row.unwrap() + 1;
        // Give the answer about the cursor time to arrive before the click.
        terminal.wait("the question about the cursor", |term| {
            term.raw.windows(4).any(|bytes| bytes == b"\x1b[6n")
        });
        terminal.send(&format!("\x1b[<0;6;{row}M\x1b[<0;6;{row}m"));
        terminal.wait_for("Your brand color");
        terminal.send("\x12"); // ctrl+r
        terminal.wait_for("#ff7a45");
        terminal.send("\x03"); // ctrl+c
        terminal.wait("the end", |term| term.raw.ends_with(b"\x1b[?25h"));
        program.join().unwrap();
        assert_eq!(modes(&device), before);
        let left = terminal.rows().join("\n");
        assert!(left.contains("brand = \"#ff7a45\""), "{left}");
        assert!(left.contains("Start your own with termui-kit"), "{left}");
        assert!(!left.contains("Your brand color"), "{left}");
        assert!(terminal.raw.windows(8).any(|bytes| bytes == b"\x1b[?1000l"));
    }
}

/// Every screen as text, to look at: `cargo test --all-features --example showcase look_at -- --ignored --nocapture`.
#[test]
#[ignore = "prints every screen for a person to look at"]
fn look_at_every_screen() {
    let width = std::env::var("WIDTH").map_or(80, |width| width.parse().unwrap());
    for (name, driver) in everywhere(width, DARK) {
        println!("\n#### {name} at {width}\n{}", screen(&driver));
    }
}
