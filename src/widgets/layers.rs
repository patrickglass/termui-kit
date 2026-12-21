//! A stack of the app's own layers (a menu over a composer, a palette over
//! a submenu). Events go to the top layer first and fall through to the
//! layers below while each one ignores them.
//!
//! A layer pushed with a grace period swallows keys that arrive right after
//! it opens, so a key typed just before a prompt appeared does not answer it.
//! The grace ends after 1.5 s, or after 425 ms without a key, whichever comes
//! first. Reopening the same layer id within 500 ms of closing it skips the
//! grace. Grace is off unless a layer asks for it. The caller passes the time
//! as a `Duration` from any fixed start; nothing here reads the clock.

use std::time::Duration;

use crate::widgets::Handled;

/// The longest a grace period lasts, however busy the keys are.
pub const GRACE_MAX: Duration = Duration::from_millis(1500);
/// A grace period also ends after this long without a key.
pub const GRACE_QUIET: Duration = Duration::from_millis(425);
/// Reopening the same layer id within this long of closing it skips grace.
pub const REOPEN_WINDOW: Duration = Duration::from_millis(500);

/// A stack of layers, the top one first to receive events.
#[derive(Debug, Clone)]
pub struct Layers<L> {
    stack: Vec<Entry<L>>,
    /// Grace for the top layer only. Cleared whenever the stack changes.
    grace: Option<Grace>,
    /// The id and close time of the layer closed last, when it had an id.
    closed: Option<(&'static str, Duration)>,
}

#[derive(Debug, Clone)]
struct Entry<L> {
    layer: L,
    id: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
struct Grace {
    opened_at: Duration,
    last_key_at: Duration,
}

impl<L> Default for Layers<L> {
    fn default() -> Self {
        Self {
            stack: Vec::new(),
            grace: None,
            closed: None,
        }
    }
}

impl<L> Layers<L> {
    /// An empty stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push a layer with no grace period.
    pub fn push(&mut self, layer: L) {
        self.stack.push(Entry { layer, id: None });
        self.grace = None;
    }

    /// Push a layer that ignores keys for a short grace period, identified by
    /// `id` so that reopening it right after closing skips the grace. `now` is
    /// the time it opens.
    pub fn push_with_grace(&mut self, id: &'static str, layer: L, now: Duration) {
        let reopened = matches!(
            self.closed,
            Some((closed, at)) if closed == id && now.saturating_sub(at) < REOPEN_WINDOW
        );
        self.stack.push(Entry {
            layer,
            id: Some(id),
        });
        self.grace = (!reopened).then_some(Grace {
            opened_at: now,
            last_key_at: now,
        });
    }

    /// Remove and return the top layer. `now` is the time it closes.
    pub fn pop(&mut self, now: Duration) -> Option<L> {
        let entry = self.stack.pop()?;
        self.grace = None;
        self.closed = entry.id.map(|id| (id, now));
        Some(entry.layer)
    }

    /// The top layer, which receives events first.
    pub fn top(&self) -> Option<&L> {
        self.stack.last().map(|entry| &entry.layer)
    }

    /// The top layer, mutably.
    pub fn top_mut(&mut self) -> Option<&mut L> {
        self.stack.last_mut().map(|entry| &mut entry.layer)
    }

    /// True when no layer is open.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// The number of open layers.
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// Whether a key that arrives at `now` may reach the layers. False means
    /// the top layer is still in its grace period and the key is swallowed. A
    /// swallowed key counts as input, which keeps the quiet period running.
    pub fn admit_key(&mut self, now: Duration) -> bool {
        let Some(grace) = &mut self.grace else {
            return true;
        };
        let expired = now.saturating_sub(grace.opened_at) >= GRACE_MAX
            || now.saturating_sub(grace.last_key_at) >= GRACE_QUIET;
        if expired {
            self.grace = None;
            return true;
        }
        grace.last_key_at = now;
        false
    }

    /// Offer `event` to the top layer, then to each layer below while each
    /// returns [`Handled::Ignored`]. The first answer that is not ignored is
    /// the result; when every layer ignores the event, so does the result.
    pub fn route<E, A>(
        &mut self,
        event: &E,
        mut offer: impl FnMut(&mut L, &E) -> Handled<A>,
    ) -> Handled<A> {
        for entry in self.stack.iter_mut().rev() {
            let answer = offer(&mut entry.layer, event);
            if answer.used() {
                return answer;
            }
        }
        Handled::Ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyModifiers};

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Layer {
        Composer,
        Menu(u8),
    }

    #[test]
    fn push_and_pop_track_the_top_layer() {
        let mut layers = Layers::new();
        assert!(layers.is_empty());
        layers.push(Layer::Composer);
        layers.push(Layer::Menu(1));
        assert_eq!(layers.len(), 2);
        assert_eq!(layers.top(), Some(&Layer::Menu(1)));
        assert_eq!(layers.pop(Duration::ZERO), Some(Layer::Menu(1)));
        assert_eq!(layers.top(), Some(&Layer::Composer));
        assert_eq!(layers.pop(Duration::ZERO), Some(Layer::Composer));
        assert_eq!(layers.pop(Duration::ZERO), None);
        assert!(layers.is_empty());
    }

    #[test]
    fn top_mut_edits_only_the_top_layer() {
        let mut layers = Layers::new();
        layers.push(Layer::Composer);
        layers.push(Layer::Menu(1));
        if let Some(Layer::Menu(index)) = layers.top_mut() {
            *index = 5;
        }
        assert_eq!(layers.top(), Some(&Layer::Menu(5)));
        layers.pop(Duration::ZERO);
        assert_eq!(layers.top(), Some(&Layer::Composer));
    }

    #[test]
    fn events_go_to_the_top_first_and_fall_through_while_ignored() {
        let mut layers = Layers::new();
        layers.push(Layer::Composer);
        layers.push(Layer::Menu(1));
        let mut offer = |layer: &mut Layer, event: &char| match (layer, event) {
            (Layer::Menu(_), 'm') => Handled::Action("menu took it"),
            (Layer::Composer, 'c') => Handled::Action("composer took it"),
            _ => Handled::Ignored,
        };
        assert_eq!(
            layers.route(&'m', &mut offer),
            Handled::Action("menu took it")
        );
        assert_eq!(
            layers.route(&'c', &mut offer),
            Handled::Action("composer took it"),
            "the menu ignored it, so it fell through"
        );
        assert_eq!(layers.route(&'z', &mut offer), Handled::Ignored);
    }

    #[test]
    fn a_layer_that_uses_an_event_stops_it_from_reaching_lower_layers() {
        let mut layers = Layers::new();
        layers.push(Layer::Composer);
        layers.push(Layer::Menu(1));
        let mut calls = Vec::new();
        let result = layers.route(&'k', &mut |layer: &mut Layer, _: &char| {
            calls.push(layer.clone());
            Handled::<()>::Consumed
        });
        assert_eq!(result, Handled::Consumed);
        assert_eq!(calls, vec![Layer::Menu(1)], "the composer never saw it");
    }

    #[test]
    fn routing_key_events_uses_the_same_helper() {
        let mut layers = Layers::new();
        layers.push(Layer::Composer);
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let result = layers.route(&key, &mut |_: &mut Layer, event: &KeyEvent| {
            if event.code == KeyCode::Char('x') {
                Handled::Action("typed")
            } else {
                Handled::Ignored
            }
        });
        assert_eq!(result, Handled::Action("typed"));
    }

    #[test]
    fn no_layer_asks_for_grace_by_default() {
        let mut layers = Layers::new();
        layers.push(Layer::Menu(1));
        assert!(layers.admit_key(Duration::ZERO));
        assert!(layers.admit_key(Duration::ZERO));
    }

    #[test]
    fn grace_swallows_keys_until_the_quiet_period_passes_without_one() {
        let quiet = GRACE_QUIET;
        let mut layers = Layers::new();
        layers.push_with_grace("palette", Layer::Menu(1), Duration::ZERO);
        assert!(!layers.admit_key(quiet / 2));
        assert!(
            !layers.admit_key(quiet),
            "half the quiet period after the last swallowed key"
        );
        assert!(
            layers.admit_key(quiet * 2),
            "a whole quiet period without a key ends the grace"
        );
        assert!(layers.admit_key(quiet * 2), "and the next key passes too");
    }

    #[test]
    fn grace_ends_at_its_ceiling_even_when_keys_keep_coming() {
        let step = GRACE_QUIET / 2;
        let mut layers = Layers::new();
        layers.push_with_grace("palette", Layer::Menu(1), Duration::ZERO);
        let mut now = step;
        while now < GRACE_MAX {
            assert!(!layers.admit_key(now), "at {now:?}");
            now += step;
        }
        assert!(layers.admit_key(GRACE_MAX), "the ceiling ends the grace");
    }

    #[test]
    fn reopening_the_same_layer_right_after_closing_it_skips_grace() {
        let closed = GRACE_MAX;
        let reopened = closed + REOPEN_WINDOW / 2;
        let mut layers = Layers::new();
        layers.push_with_grace("theme", Layer::Menu(1), Duration::ZERO);
        layers.pop(closed);
        layers.push_with_grace("theme", Layer::Menu(2), reopened);
        assert!(
            layers.admit_key(reopened),
            "reopened within the window: no grace"
        );
    }

    #[test]
    fn a_different_layer_or_a_late_reopen_still_gets_grace() {
        let closed = GRACE_MAX;
        let opened = closed + REOPEN_WINDOW / 2;
        let mut layers = Layers::new();
        layers.push_with_grace("theme", Layer::Menu(1), Duration::ZERO);
        layers.pop(closed);
        layers.push_with_grace("model", Layer::Menu(2), opened);
        assert!(!layers.admit_key(opened), "another id gets grace");
        layers.pop(opened);
        let late = opened + REOPEN_WINDOW;
        layers.push_with_grace("model", Layer::Menu(3), late);
        assert!(
            !layers.admit_key(late),
            "the reopen came a whole window after closing"
        );
    }

    #[test]
    fn a_plain_push_or_a_pop_clears_the_grace_of_the_layer_it_covers() {
        let mut layers = Layers::new();
        layers.push_with_grace("palette", Layer::Menu(1), Duration::ZERO);
        layers.push(Layer::Composer);
        assert!(layers.admit_key(Duration::ZERO), "the new top has no grace");

        let mut layers = Layers::new();
        layers.push_with_grace("palette", Layer::Menu(1), Duration::ZERO);
        layers.pop(Duration::ZERO);
        layers.push(Layer::Menu(2));
        assert!(layers.admit_key(Duration::ZERO));
    }

    #[test]
    fn an_empty_stack_admits_every_key() {
        let mut layers: Layers<Layer> = Layers::new();
        assert!(
            layers.admit_key(Duration::ZERO),
            "an empty stack admits keys"
        );
    }
}
