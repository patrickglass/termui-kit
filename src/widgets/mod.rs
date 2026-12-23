//! Reusable widgets. Each holds its own state, takes input through
//! `handle`, and draws itself for a width into a [`crate::layout::Block`]
//! with the styles of a [`crate::theme::Theme`].

pub mod band;
pub mod card;
pub mod choice;
pub mod controls;
pub mod field;
pub mod filter_list;
pub mod form;
pub mod grid;
pub mod layers;
pub mod list;
pub mod media;
pub mod meter;
pub mod number;
pub mod picker;
pub mod report;
pub mod screen;
pub mod scroll;
pub mod spinner;
pub mod steps;
pub mod table;
pub mod tabs;
pub mod text_input;

/// A named sample: `widget: state`, and its drawing at a width.
#[cfg(any(test, feature = "samples"))]
pub type Sample = (&'static str, Box<dyn Fn(u16) -> crate::layout::Block>);

/// Every widget in representative states, for a gallery (the `samples`
/// feature) and for the tests that check each one fits every width. Key
/// help (`keys::help_line`, `keys::help_table`) is included.
#[cfg(any(test, feature = "samples"))]
pub fn samples(theme: &crate::theme::Theme) -> Vec<Sample> {
    let mut all = text_input::samples(theme);
    all.extend(choice::samples(theme));
    all.extend(grid::samples(theme));
    all.extend(list::samples(theme));
    all.extend(filter_list::samples(theme));
    all.extend(table::samples(theme));
    all.extend(scroll::samples(theme));
    all.extend(spinner::samples(theme));
    all.extend(controls::samples(theme));
    all.extend(picker::samples(theme));
    all.extend(field::samples(theme));
    all.extend(number::samples(theme));
    all.extend(form::samples(theme));
    all.extend(screen::samples(theme));
    all.extend(tabs::samples(theme));
    all.extend(card::samples(theme));
    all.extend(media::samples(theme));
    all.extend(crate::keys::samples(theme));
    all.extend(band::samples(theme));
    all.extend(steps::samples(theme));
    all.extend(meter::samples(theme));
    all.extend(report::samples(theme));
    all.extend(crate::markdown::samples(theme));
    all
}

/// A line whose text carries `style` on its span rather than on the line,
/// so a [`crate::layout::Panel`], which keeps only spans, still draws it
/// styled.
pub(crate) fn styled_line(
    text: impl Into<std::borrow::Cow<'static, str>>,
    style: crate::text::Style,
) -> crate::text::Line {
    crate::text::Line::from(crate::text::Span::styled(text, style))
}

/// What a widget did with an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled<A> {
    /// Not for this widget; the caller may offer it to something else.
    Ignored,
    /// Used, and the widget's state may have changed; nothing more to do.
    Consumed,
    /// Used, and the widget reports `A` (an option was chosen, text was
    /// submitted, the widget was dismissed).
    Action(A),
}

impl<A> Handled<A> {
    /// True unless the event was ignored.
    pub fn used(&self) -> bool {
        !matches!(self, Self::Ignored)
    }

    /// The same result with the action mapped.
    pub fn map<B>(self, map: impl FnOnce(A) -> B) -> Handled<B> {
        match self {
            Self::Ignored => Handled::Ignored,
            Self::Consumed => Handled::Consumed,
            Self::Action(action) => Handled::Action(map(action)),
        }
    }
}
