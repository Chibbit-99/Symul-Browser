//! Native focus evidence for the dedicated, synthetic split geometry runner.
//! This module is linked only by the Linux CEF test build.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
use symul_chrome::TabId;

use super::{navigation::ACTIVE_VIEW_ID, tabs::Tabs};

const APPLY_ID: i32 = 9_061;
const GUTTER_ID: i32 = 9_062;
const WIDTH: i32 = 1_000;
const PANE: i32 = 496;
const GAP: i32 = 8;

type Reveal = fn(&Window, &Tabs) -> bool;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    fn marker_key(self) -> i32 {
        match self {
            Self::Left => 74,  // J
            Self::Right => 75, // K
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stage {
    Arming { attempt: u64, stale_seen: bool },
    Revealing,
    RightFocus,
    RightKey,
    ProbeQueued,
    ProbeRunning,
    ProbeVetoed,
    LeftFocus,
    LeftKey,
    Verified,
    Failed,
}

impl Stage {
    fn owner(self) -> Option<Side> {
        match self {
            Self::Revealing | Self::RightFocus | Self::LeftKey | Self::Verified => Some(Side::Left),
            Self::RightKey
            | Self::ProbeQueued
            | Self::ProbeRunning
            | Self::ProbeVetoed
            | Self::LeftFocus => Some(Side::Right),
            Self::Arming { .. } | Self::Failed => None,
        }
    }
}

struct ViewKey {
    id: TabId,
    view: BrowserView,
    browser: Browser,
}

struct Identity {
    tabs: Weak<Tabs>,
    window: Window,
    button: Button,
    body: View,
    deck: Panel,
    keys: [ViewKey; 2],
    reveal: Reveal,
}

struct Record {
    identity: Rc<Identity>,
    stage: Stage,
}

thread_local! {
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
}

fn same(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn same_browser(left: &Browser, right: &Browser) -> bool {
    left.is_valid() != 0
        && right.is_valid() != 0
        && left.identifier() > 0
        && left.identifier() == right.identifier()
        && left.is_same(Some(&mut right.clone())) != 0
}

fn active_ui(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && window.is_active() != 0
}

impl ViewKey {
    fn capture(id: TabId, view: &BrowserView) -> Option<Self> {
        let browser = view.browser()?;
        (browser.is_valid() != 0 && browser.identifier() > 0).then(|| Self {
            id,
            view: view.clone(),
            browser,
        })
    }

    fn live(&self, window: &Window, id: TabId, view: &BrowserView) -> Option<()> {
        (self.id == id
            && view.is_attached() != 0
            && view.runtime_style() == RuntimeStyle::ALLOY
            && same(&View::from(view), &View::from(&self.view))
            && same(&View::from(&view.window()?), &View::from(window))
            && same_browser(&view.browser()?, &self.browser))
        .then_some(())
    }
}

impl Identity {
    fn capture(window: &Window, button: &Button, tabs: Weak<Tabs>, reveal: Reveal) -> Option<Self> {
        if !active_ui(window)
            || button.id() != APPLY_ID
            || button.is_attached() == 0
            || button.is_drawn() == 0
            || button.is_enabled() == 0
            || !same(&View::from(&button.window()?), &View::from(window))
            || !same(&window.view_for_id(APPLY_ID)?, &View::from(button))
        {
            return None;
        }
        let owner = tabs.upgrade()?;
        let members = owner.split_fixture_members(window)?;
        let body = owner.split_fixture_body_anchor(window)?;
        let [(left_id, left), (right_id, right)] = members.members;
        let a = ViewKey::capture(left_id, &left)?;
        let b = ViewKey::capture(right_id, &right)?;
        if a.id == b.id || a.browser.identifier() == b.browser.identifier() {
            return None;
        }
        Some(Self {
            tabs,
            window: window.clone(),
            button: button.clone(),
            body,
            deck: members.deck,
            keys: [a, b],
            reveal,
        })
    }

    fn member(&self, side: Side) -> &ViewKey {
        &self.keys[side.index()]
    }

    fn mounted(&self) -> Option<View> {
        if !active_ui(&self.window) {
            return None;
        }
        let tabs = self.tabs.upgrade()?;
        let members = tabs.split_fixture_members(&self.window)?;
        let body = tabs.split_fixture_body_anchor(&self.window)?;
        let [(left_id, left), (right_id, right)] = members.members;
        self.keys[0].live(&self.window, left_id, &left)?;
        self.keys[1].live(&self.window, right_id, &right)?;
        if members.active != left_id
            || right.id() != 0
            || !same(
                &self.window.view_for_id(ACTIVE_VIEW_ID)?,
                &View::from(&left),
            )
            || !same(&View::from(&members.deck), &View::from(&self.deck))
            || !same(&body, &self.body)
            || !(0..self.window.child_view_count())
                .filter_map(|index| i32::try_from(index).ok())
                .any(|index| {
                    self.window
                        .child_view_at(index)
                        .is_some_and(|child| same(&child, &self.body))
                })
            || self.deck.child_view_count() != 3
            || !same(&self.deck.child_view_at(0)?, &View::from(&left))
            || !same(&self.deck.child_view_at(2)?, &View::from(&right))
        {
            return None;
        }
        let gutter = self.deck.child_view_at(1)?;
        (gutter.id() == GUTTER_ID && gutter.is_attached() != 0).then_some(gutter)
    }

    fn geometry(&self, paired: bool) -> Option<()> {
        let gutter = self.mounted()?;
        let area = self.deck.bounds();
        let a = &self.keys[0].view;
        let b = &self.keys[1].view;
        if area.width != WIDTH || area.height <= 0 || a.is_drawn() == 0 {
            return None;
        }
        let rect = |r: Rect, x, width| (r.x, r.y, r.width, r.height) == (x, 0, width, area.height);
        if paired {
            (gutter.is_drawn() != 0
                && b.is_drawn() != 0
                && rect(a.bounds(), 0, PANE)
                && rect(gutter.bounds(), PANE, GAP)
                && rect(b.bounds(), PANE + GAP, PANE))
            .then_some(())
        } else {
            (b.is_visible() == 0
                && b.is_drawn() == 0
                && gutter.is_visible() == 0
                && gutter.is_drawn() == 0
                && rect(a.bounds(), 0, WIDTH))
            .then_some(())
        }
    }

    fn button_focused(&self) -> bool {
        self.window.focused_view().is_some_and(|focused| {
            same(&focused, &View::from(&self.button))
                && self.button.has_focus() != 0
                && self.keys.iter().all(|key| key.view.has_focus() == 0)
        })
    }

    fn page_focused(&self, side: Side) -> bool {
        let view = &self.member(side).view;
        let other = &self.keys[1 - side.index()].view;
        view.is_drawn() != 0
            && view.has_focus() != 0
            && other.has_focus() == 0
            && self
                .window
                .focused_view()
                .is_some_and(|focused| same(&focused, &View::from(view)))
    }

    fn source(&self, id: TabId, browser: &Browser) -> Option<Side> {
        [Side::Left, Side::Right].into_iter().find(|side| {
            let key = self.member(*side);
            key.id == id && same_browser(browser, &key.browser)
        })
    }
}

fn snapshot() -> Option<(Rc<Identity>, Stage)> {
    RECORD.with(|state| {
        let state = state.try_borrow().ok()?;
        let record = state.as_ref()?;
        Some((Rc::clone(&record.identity), record.stage))
    })
}

fn replace(identity: &Rc<Identity>, expected: Stage, next: Stage) -> bool {
    RECORD.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        let Some(record) = state.as_mut() else {
            return false;
        };
        if !Rc::ptr_eq(identity, &record.identity) || record.stage != expected {
            return false;
        }
        record.stage = next;
        true
    })
}

fn fail(message: &'static str) {
    if let Some((identity, before)) = snapshot()
        && before != Stage::Failed
        && replace(&identity, before, Stage::Failed)
    {
        eprintln!("Split focus: {message}.");
    }
}

/// The fixture caller already laid out one visible pane at the measured
/// 1000px width. Do not hide or disable Apply until the barrier proves the
/// real legacy focus request moved native focus away from it.
pub(super) fn start(window: &Window, button: &Button, tabs: Weak<Tabs>, reveal: Reveal) -> bool {
    if snapshot().is_some() {
        return false;
    }
    let Some(identity) = Identity::capture(window, button, tabs, reveal).map(Rc::new) else {
        return false;
    };
    if identity.geometry(false).is_none() {
        return false;
    }
    button.request_focus();
    if !identity.button_focused() {
        return false;
    }
    identity.keys[0].view.request_focus();
    if !identity.button_focused() {
        // RequestFocus must post, not restore the WebView on this stack.
        return false;
    }
    let first = Stage::Arming {
        attempt: 1,
        stale_seen: false,
    };
    RECORD.with(|state| {
        *state.borrow_mut() = Some(Record {
            identity: Rc::clone(&identity),
            stage: first,
        });
    });
    let mut cancelled = Barrier::new(1);
    let posted_cancelled = post_task(ThreadId::UI, Some(&mut cancelled)) != 0;
    let rearmed = replace(
        &identity,
        first,
        Stage::Arming {
            attempt: 2,
            stale_seen: false,
        },
    );
    let mut current = Barrier::new(2);
    if posted_cancelled && rearmed && post_task(ThreadId::UI, Some(&mut current)) != 0 {
        true
    } else {
        fail("same-UI barrier could not be posted");
        false
    }
}

fn barrier(attempt: u64) {
    let Some((
        identity,
        stage @ Stage::Arming {
            attempt: current,
            stale_seen,
        },
    )) = snapshot()
    else {
        return;
    };
    if identity.geometry(false).is_none() {
        fail("one-pane geometry changed before reveal");
        return;
    }
    if attempt != current {
        if attempt == 1
            && current == 2
            && !stale_seen
            && replace(
                &identity,
                stage,
                Stage::Arming {
                    attempt: current,
                    stale_seen: true,
                },
            )
        {
            println!("Split focus: cancelled barrier rejected without reveal.");
        } else {
            fail("unexpected stale barrier");
        }
        return;
    }
    if !stale_seen || !identity.page_focused(Side::Left) || identity.button_focused() {
        fail("the posted legacy focus was not proven before reveal");
        return;
    }
    if !replace(&identity, stage, Stage::Revealing) {
        fail("reveal lost its exact attempt");
        return;
    }
    let revealed = identity
        .tabs
        .upgrade()
        .is_some_and(|tabs| (identity.reveal)(&identity.window, &tabs));
    if !revealed
        || identity.geometry(true).is_none()
        || !identity.page_focused(Side::Left)
        || !replace(&identity, Stage::Revealing, Stage::RightFocus)
    {
        fail("paired layout did not preserve the left native owner");
        return;
    }
    println!("Split focus: posted legacy focus verified before reveal.");
}

pub(super) fn exclusive(window: &Window) -> bool {
    snapshot().is_some_and(|(identity, _)| same(&View::from(window), &View::from(&identity.window)))
}

pub(super) fn participating(id: TabId) -> bool {
    snapshot().is_some_and(|(identity, _)| identity.keys.iter().any(|key| key.id == id))
}

pub(super) fn focus_handler(id: TabId) -> Option<FocusHandler> {
    participating(id).then(|| WitnessFocus::new(id))
}

pub(super) fn input_handler(id: TabId) -> Option<InputHandler> {
    participating(id).then(|| WitnessInput::new(id))
}

/// The fixture window calls this during its normal destroy path, before the
/// main Tabs object releases its views. Do not retain native refs on shutdown.
pub(super) fn retire() -> bool {
    let record = RECORD.with(|state| state.borrow_mut().take());
    record.is_some_and(|record| record.stage == Stage::Verified)
}

fn observed_focus(id: TabId, browser: &Browser) {
    let Some((identity, stage)) = snapshot() else {
        return;
    };
    let Some(side) = identity.source(id, browser) else {
        return;
    };
    let next = match (stage, side) {
        (Stage::RightFocus, Side::Right) => Stage::RightKey,
        (Stage::LeftFocus, Side::Left) => Stage::LeftKey,
        _ => return,
    };
    // OnGotFocus has no click provenance. The native FocusManager and exact
    // drawn View must already agree, independently of the callback.
    if identity.geometry(true).is_some()
        && identity.page_focused(side)
        && replace(&identity, stage, next)
    {
        match side {
            Side::Right => println!("Split focus: right native owner witnessed."),
            Side::Left => println!("Split focus: left native owner witnessed again."),
        }
    }
}

fn allow_native_focus(id: TabId, browser: Option<&Browser>) -> bool {
    let Some((identity, stage)) = snapshot() else {
        return true;
    };
    if matches!(stage, Stage::Arming { .. }) {
        return true;
    }
    let (Some(owner), Some(side)) = (
        stage.owner(),
        browser.and_then(|browser| identity.source(id, browser)),
    ) else {
        return false;
    };
    if identity.geometry(true).is_none() {
        return false;
    }
    if side == owner {
        return true;
    }
    if side == Side::Left && stage == Stage::ProbeRunning && identity.page_focused(Side::Right) {
        let _ = replace(&identity, stage, Stage::ProbeVetoed);
    }
    false
}

fn run_probe() {
    let Some((identity, stage @ Stage::ProbeQueued)) = snapshot() else {
        return;
    };
    if identity.geometry(true).is_none()
        || !identity.page_focused(Side::Right)
        || !replace(&identity, stage, Stage::ProbeRunning)
    {
        fail("the peer-focus probe lost the exact right owner");
        return;
    }
    let Some(host) = identity.keys[0].browser.host() else {
        fail("the inactive fixture browser lost its host");
        return;
    };
    // Deliberately run outside any CEF focus callback; SetFocus on the UI
    // thread invokes native OnSetFocus in this call, not through a fake hook.
    host.set_focus(1);
    if identity.geometry(true).is_none()
        || !identity.page_focused(Side::Right)
        || !replace(&identity, Stage::ProbeVetoed, Stage::LeftFocus)
    {
        fail("nonowner native focus was not independently vetoed");
        return;
    }
    println!("Split focus: nonowner native focus blocked.");
}

fn marker_key(
    id: TabId,
    browser: &Browser,
    event: &KeyboardInputEvent,
    context: &InputEventContext,
) -> bool {
    let Some((identity, stage)) = snapshot() else {
        return false;
    };
    let Some(side) = stage.owner() else {
        return false;
    };
    if identity.source(id, browser) != Some(side)
        || identity.geometry(true).is_none()
        || !identity.page_focused(side)
        || context.focus_on_editable_field != 0
    {
        return false;
    }
    let excluded = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0
        | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
    if event.modifiers & excluded != 0 {
        return false;
    }
    let key = side.marker_key();
    match event.type_ {
        KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN if event.windows_key_code == key => {
            match stage {
                Stage::RightKey => {
                    let mut probe = Probe::new();
                    if replace(&identity, stage, Stage::ProbeQueued)
                        && post_task(ThreadId::UI, Some(&mut probe)) != 0
                    {
                        true
                    } else {
                        fail("the peer-focus probe could not be posted");
                        false
                    }
                }
                Stage::LeftKey
                    if super::split_geometry_fixture::finish_focus_parent_gate()
                        && replace(&identity, stage, Stage::Verified) =>
                {
                    println!("Split focus: ordered native owner key path verified.");
                    true
                }
                _ => false,
            }
        }
        KeyEventType::CHAR => event.windows_key_code == key || event.windows_key_code == key + 32,
        KeyEventType::KEYUP => event.windows_key_code == key,
        _ => false,
    }
}

wrap_task! {
    struct Barrier {
        attempt: u64,
    }

    impl Task {
        fn execute(&self) {
            barrier(self.attempt);
        }
    }
}

wrap_task! {
    struct Probe {}

    impl Task {
        fn execute(&self) {
            run_probe();
        }
    }
}

wrap_focus_handler! {
    struct WitnessFocus {
        id: TabId,
    }

    impl FocusHandler {
        fn on_set_focus(&self, browser: Option<&mut Browser>, _source: FocusSource) -> i32 {
            i32::from(!allow_native_focus(self.id, browser.as_deref()))
        }

        fn on_got_focus(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                observed_focus(self.id, browser);
            }
        }
    }
}

wrap_input_handler! {
    struct WitnessInput {
        id: TabId,
    }

    impl InputHandler {
        fn on_pre_keyboard_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyboardInputEvent>,
            context: Option<&InputEventContext>,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let (Some(browser), Some(event), Some(context)) = (browser, event, context) else {
                return 1;
            };
            i32::from(!marker_key(self.id, browser, event, context))
        }
    }
}
