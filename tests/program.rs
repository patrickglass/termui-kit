//! What a running program does with the mouse and when it quits, on an
//! emulated terminal.
#![cfg(feature = "testing")]

use std::convert::Infallible;
use std::time::Duration;

use termui::input::{Input, KeyCode, KeyModifiers};
use termui::layout::{Block, HitId, Size};
use termui::runtime::{Cx, Event, Model};
use termui::testing::Driver;
use termui::text::Line;

/// Three rows that can be clicked. `p` prints a line, `m` switches the mouse.
struct Rows {
    mouse: bool,
    clicked: Vec<Option<u32>>,
    frames: u32,
}

impl Model for Rows {
    type Msg = ();
    type Effect = Infallible;

    fn update(&mut self, event: Event<()>, cx: &mut Cx<Infallible>) {
        match event {
            Event::Input(Input::Mouse(mouse)) => {
                self.clicked.push(mouse.hit.map(|hit| hit.index));
            }
            Event::Input(Input::Key(key)) if key.code == KeyCode::Char('p') => {
                cx.print([Line::raw("printed")]);
            }
            Event::Input(Input::Key(key)) if key.code == KeyCode::Char('m') => {
                self.mouse = !self.mouse;
            }
            Event::Input(Input::Key(key)) if key.code == KeyCode::Char('q') => {
                cx.print([Line::raw("the report")]);
                cx.quit();
            }
            Event::Input(Input::Key(_)) => cx.frame_in(Duration::from_secs(2)),
            Event::Frame => self.frames += 1,
            _ => {}
        }
    }

    fn view(&self, size: Size) -> Block {
        let mut block = Block::new(size.width);
        for (index, name) in ["one", "two", "three"].into_iter().enumerate() {
            block.push_hit(name, HitId::new("row", index as u32));
        }
        block
    }

    fn mouse(&self) -> bool {
        self.mouse
    }
}

fn driver(mouse: bool) -> Driver<Rows> {
    let rows = Rows {
        mouse,
        clicked: Vec::new(),
        frames: 0,
    };
    Driver::new(rows, Size::new(20, 10))
}

/// The live area starts at the top of a new terminal, not at the bottom.
#[test]
fn a_click_finds_the_row_it_is_on_wherever_the_live_area_is() {
    let mut driver = driver(true);
    driver.click("two");
    for _ in 0..4 {
        driver.type_text("p");
    }
    driver.click("one");
    // Enough to scroll the terminal.
    for _ in 0..12 {
        driver.type_text("p");
    }
    driver.click("three");
    driver.resize(Size::new(20, 14));
    driver.click("two");
    assert_eq!(driver.model().clicked, [Some(1), Some(0), Some(2), Some(1)]);
}

#[test]
fn a_click_below_the_live_area_hits_nothing() {
    let mut driver = driver(true);
    driver.click_at(0, 8);
    assert_eq!(driver.model().clicked, [None]);
}

#[test]
fn the_mouse_can_be_switched_on_while_running() {
    let mut driver = driver(false);
    driver.type_text("m");
    driver.click("three");
    assert_eq!(driver.model().clicked, [Some(2)]);
}

#[test]
fn a_test_moves_time_without_waiting() {
    let mut driver = driver(false);
    driver.key(KeyCode::Enter, KeyModifiers::NONE);
    driver.advance(Duration::from_secs(1));
    assert_eq!(driver.model().frames, 0);
    driver.advance(Duration::from_secs(1));
    assert_eq!(driver.model().frames, 1);
}

/// The driver ends as a real terminal does: the report, and nothing after it.
#[test]
fn a_report_is_left_where_a_tall_live_area_was() {
    let mut driver = driver(false);
    driver.resize(Size::new(20, 4));
    driver.type_text("q");
    driver.finish(&[]).unwrap();
    assert_eq!(driver.screen()[0], "the report");
    assert!(driver.screen()[1..].iter().all(String::is_empty));
}
