//! Opt-in hosted diagnostics only. BoxLayout remains the sole bounds writer.

use std::{cell::{Cell, RefCell}, rc::Rc};

use cef::*;
use symul_layout::split_pair::{SplitPair, SplitProjection};

struct Pair {
    deck: View,
    window: View,
    children: [View; 3],
    browsers: [i32; 2],
    plan: SplitPair<i32>,
}

struct Experiment {
    pair: Rc<Pair>,
    exact: bool,
    samples: [u32; 2],
    wrong: bool,
    below_gate: u32,
}

thread_local! {
    static ACTIVE: RefCell<Option<Experiment>> = const { RefCell::new(None) };
    static PREFERRING: Cell<bool> = const { Cell::new(false) };
}

const SLOTS: [i32; 2] = [0, 2];
const CALIBRATION: [i32; 2] = [1000, 748];

fn same(a: &View, b: &View) -> bool {
    a.is_valid() != 0 && b.is_valid() != 0 && a.is_same(Some(&mut b.clone())) != 0
}

pub(super) fn install(
    deck: &Panel,
    leading: &BrowserView,
    spacer: &Panel,
    trailing: &BrowserView,
    browsers: [i32; 2],
) -> Option<()> {
    if currently_on(ThreadId::UI) == 0 || browsers[0] == browsers[1] {
        return None;
    }
    let mut plan = SplitPair::default();
    let live = |id| browsers.contains(&id);
    if !plan.show_single(browsers[0], live) || !plan.pair_with(browsers[1], live) {
        return None;
    }
    let pair = Rc::new(Pair {
        deck: View::from(deck),
        window: View::from(&deck.window()?),
        children: [View::from(leading), View::from(spacer), View::from(trailing)],
        browsers,
        plan,
    });
    pair.valid()?;
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        if active.is_some() {
            return None;
        }
        *active = Some(Experiment {
            pair,
            exact: false,
            samples: [0; 2],
            wrong: false,
            below_gate: 0,
        });
        Some(())
    })
}

impl Pair {
    fn valid(&self) -> Option<()> {
        let deck = self.deck.as_panel()?;
        if deck.child_view_count() != 3
            || !same(&View::from(&deck.window()?), &self.window)
        {
            return None;
        }
        for (i, expected) in self.children.iter().enumerate() {
            let actual = deck.child_view_at(i32::try_from(i).ok()?)?;
            if !same(&actual, expected) || !same(&actual.parent_view()?, &self.deck) {
                return None;
            }
        }
        for (i, slot) in SLOTS.into_iter().enumerate() {
            let browser = deck.child_view_at(slot)?.as_browser_view()?.browser()?;
            if browser.is_valid() == 0 || browser.identifier() != self.browsers[i] {
                return None;
            }
        }
        Some(())
    }

    fn slot(&self, view: &View) -> Option<usize> {
        SLOTS.into_iter().position(|slot| {
            usize::try_from(slot).ok().is_some_and(|i| same(view, &self.children[i]))
        })
    }

    fn all_visible(&self) -> bool {
        self.children.iter().all(|child| child.is_visible() != 0)
    }

    fn expected(&self, slot: usize) -> Option<Rect> {
        let host = self.deck.bounds();
        let width = u32::try_from(host.width).ok()?;
        let SplitProjection::Paired { widths, .. } = self.plan.project(width) else {
            return None;
        };
        let a = i32::try_from(widths.leading()).ok()?;
        let b = i32::try_from(widths.trailing()).ok()?;
        let gap = i32::try_from(widths.gutter()).ok()?;
        if host.height <= 0 {
            return None;
        }
        let (x, width) = if slot == 0 { (0, a) } else { (a + gap, b) };
        Some(Rect { x, y: 0, width, height: host.height })
    }
}

fn state() -> Option<(Rc<Pair>, bool)> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    ACTIVE.with(|active| {
        active.borrow().as_ref().map(|state| (Rc::clone(&state.pair), state.exact))
    })
}

fn wrong(pair: &Rc<Pair>) {
    ACTIVE.with(|active| {
        if let Some(s) = active.borrow_mut().as_mut()
            && Rc::ptr_eq(&s.pair, pair)
        {
            s.wrong = true;
        }
    });
}

/// Neither acquires ownership nor performs layout. Never call another View's
/// preferred-size API or mutate the same BoxLayout from within this query.
pub(super) fn preferred(view: &View) -> Option<Size> {
    let (pair, exact) = state()?;
    if PREFERRING.with(|running| running.replace(true)) {
        wrong(&pair);
        return None;
    }
    let result = (|| {
        let slot = pair.slot(view)?;
        pair.valid()?;
        if !pair.all_visible() {
            return None;
        }
        let width = if exact { pair.expected(slot)?.width } else { CALIBRATION[slot] };
        Some(Size { width, height: 1 })
    })();
    PREFERRING.with(|running| running.set(false));
    result
}

pub(super) fn use_exact() {
    ACTIVE.with(|active| {
        if let Some(state) = active.borrow_mut().as_mut() {
            state.exact = true;
        }
    });
}

/// Emit failures for wrong child layout notifications, not merely measured
/// final rectangles. The fixture still checks paint and ledger separately.
pub(super) fn observed(view: &View, bounds: &Rect) {
    let Some((pair, true)) = state() else { return };
    let Some(slot) = pair.slot(view) else { return };
    if pair.valid().is_none() {
        wrong(&pair);
        return;
    }
    if !pair.all_visible() {
        return;
    }
    let expected = pair.expected(slot);
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let Some(s) = active.as_mut().filter(|s| Rc::ptr_eq(&s.pair, &pair)) else {
            return;
        };
        if let Some(exact) = expected {
            s.samples[slot] = s.samples[slot].saturating_add(1);
            let actual = (bounds.x, bounds.y, bounds.width, bounds.height);
            let proposed = (exact.x, exact.y, exact.width, exact.height);
            if actual != proposed {
                eprintln!("Split constraint experiment: owned slot {slot}: {actual:?} != {proposed:?}");
                s.wrong = true;
            }
        } else {
            // The harness changes visibility only after the width control, not
            // atomically like a future product coordinator must. Don't hide that.
            s.below_gate = s.below_gate.saturating_add(1);
        }
    });
}

pub(super) fn start_witness() {
    ACTIVE.with(|active| {
        if let Some(state) = active.borrow_mut().as_mut() {
            state.samples = [0; 2];
        }
    });
}

pub(super) fn has_two_exact_samples() -> bool {
    ACTIVE.with(|active| {
        active.borrow().as_ref().is_some_and(|s| !s.wrong && s.samples.iter().all(|&count| count > 0))
    })
}

pub(super) fn below_gate_layouts() -> Option<u32> {
    ACTIVE.with(|active| {
        let active = active.borrow();
        let state = active.as_ref()?;
        (state.exact && !state.wrong).then_some(state.below_gate)
    })
}

pub(super) fn retire() -> bool {
    ACTIVE.with(|active| {
        let Some(s) = active.borrow_mut().take() else { return false };
        eprintln!(
            "Split constraint experiment: wrong paired layouts={}, both visible below gate={}; diagnostic only, no atomic runtime suspension claim.",
            s.wrong, s.below_gate,
        );
        s.exact && !s.wrong
    })
}
