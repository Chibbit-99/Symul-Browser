//! Pointer ownership experiment for the closed-loopback split test binary only.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
use symul_chrome::TabId;

use super::{
    navigation::{ACTIVE_VIEW_ID, FOCUS_ADDRESS},
    tabs::Tabs,
};

const APPLY_ID: i32 = 9_061;
const GUTTER_ID: i32 = 9_062;
const ADDRESS_ID: i32 = 102;
const WIDTH: i32 = 1000;
const PANE: i32 = 496;
const GAP: i32 = 8;

type Project = fn(&Tabs, &Window, TabId, TabId) -> bool;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Left = 0,
    Right = 1,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Receipt {
    pointer: i32,
    time: i64,
    screen: [f32; 2],
    right_focused_at_down: bool,
    recovery_generation: Option<u64>,
}

impl Receipt {
    fn matches(self, pointer: i32, time: i64, screen: [f32; 2]) -> bool {
        self.pointer == pointer && time > self.time && self.stationary(screen)
    }

    fn stationary(self, screen: [f32; 2]) -> bool {
        screen
            .iter()
            .zip(self.screen)
            .all(|(new, old)| (new - old).abs() <= 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    LatePending,
    LateObserved,
    Ready,
    Down(Receipt),
    Up,
    AwaitRevokedUp(Receipt),
    Drained { release_time: i64, generation: u64 },
    Rearmed { release_time: i64, generation: u64 },
    RecoveryUp(Receipt),
    Right,
    Verified,
    Failed,
}

struct Member {
    id: TabId,
    view: BrowserView,
    browser: Browser,
}

struct Fixture {
    tabs: Weak<Tabs>,
    window: Window,
    button: Button,
    deck: Panel,
    members: [Member; 2],
    project: Project,
    recovery: Option<RecoveryDocuments>,
}

struct RecoveryDocuments {
    port: u16,
    identities: [(String, i64); 2],
}

struct Run {
    fixture: Rc<Fixture>,
    phase: Phase,
    between: bool,
    address_focused: bool,
    layout_generation: u64,
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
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

fn active(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && window.is_active() != 0
}

impl Member {
    fn read(id: TabId, view: BrowserView) -> Option<Self> {
        let browser = view.browser()?;
        Some(Self { id, view, browser })
    }
}

impl Fixture {
    fn member(&self, side: Side) -> &Member {
        &self.members[side as usize]
    }

    fn exact_button(&self, button: &Button) -> bool {
        active(&self.window)
            && button.is_attached() != 0
            && button.is_drawn() != 0
            && button.is_enabled() != 0
            && same(&View::from(button), &View::from(&self.button))
            && self
                .window
                .view_for_id(APPLY_ID)
                .is_some_and(|view| same(&view, &View::from(button)))
    }

    fn source(&self, id: TabId, browser: &Browser) -> Option<Side> {
        [Side::Left, Side::Right].into_iter().find(|&side| {
            let member = self.member(side);
            member.id == id && same_browser(&member.browser, browser)
        })
    }

    fn focused(&self, side: Side) -> bool {
        let view = &self.member(side).view;
        let other = &self.members[1 - side as usize].view;
        view.has_focus() != 0
            && other.has_focus() == 0
            && self
                .window
                .focused_view()
                .is_some_and(|focused| same(&focused, &View::from(view)))
    }

    fn projection(&self, side: Side) -> Option<()> {
        if !active(&self.window) {
            return None;
        }
        let members = self.tabs.upgrade()?.split_fixture_members(&self.window)?;
        let owner = self.member(side);
        if members.active != owner.id
            || !same(
                &self.window.view_for_id(ACTIVE_VIEW_ID)?,
                &View::from(&owner.view),
            )
            || !same(&View::from(&members.deck), &View::from(&self.deck))
            || self.deck.child_view_count() != 3
        {
            return None;
        }
        let area = self.deck.bounds();
        if area.width != WIDTH || area.height <= 0 {
            return None;
        }
        let gutter = self.deck.child_view_at(1)?;
        let rect = |bounds: Rect, x, width| {
            (bounds.x, bounds.y, bounds.width, bounds.height) == (x, 0, width, area.height)
        };
        if gutter.id() != GUTTER_ID || gutter.is_drawn() == 0 || !rect(gutter.bounds(), PANE, GAP) {
            return None;
        }
        for (index, (id, view)) in members.members.iter().enumerate() {
            let known = &self.members[index];
            if known.id != *id
                || view.is_attached() == 0
                || view.is_drawn() == 0
                || view.runtime_style() != RuntimeStyle::ALLOY
                || (*id != owner.id && view.id() != 0)
                || !same(&View::from(&view.window()?), &View::from(&self.window))
                || !same(&View::from(view), &View::from(&known.view))
                || !same_browser(&view.browser()?, &known.browser)
                || !same(
                    &self.deck.child_view_at(i32::try_from(index * 2).ok()?)?,
                    &View::from(view),
                )
                || !rect(view.bounds(), if index == 0 { 0 } else { PANE + GAP }, PANE)
            {
                return None;
            }
        }

        // Only the known, committed loopback documents reach this experiment.
        // Compare the actual address widget, never log or retain either value.
        let field = self.window.view_for_id(ADDRESS_ID)?.as_textfield()?;
        let raw = owner.browser.main_frame()?.url();
        let navigation = CefString::from(&raw).to_string();
        let address = CefString::from(&field.text()).to_string();
        (field.is_drawn() != 0 && !navigation.is_empty() && navigation == address).then_some(())
    }

    fn recovery_documents_match(&self) -> bool {
        self.recovery.as_ref().is_some_and(|recovery| {
            self.members.iter().enumerate().all(|(index, member)| {
                super::split_geometry_fixture::recovery_document_identity(
                    &member.browser,
                    recovery.port,
                    index != 0,
                )
                .as_ref()
                    == Some(&recovery.identities[index])
            })
        })
    }

    fn right_position(&self, event: &MouseInputEvent) -> Option<[f32; 2]> {
        let bounds = self.members[1].view.bounds_in_screen();
        let [x, y, sx, sy] = [event.x, event.y, event.screen_x, event.screen_y];
        // These fixed synthetic top-level documents have no child widgets.
        // Reject translated child/popup coordinates or uncertain captures.
        let [left, top, width, height] = [
            bounds.x as f32,
            bounds.y as f32,
            bounds.width as f32,
            bounds.height as f32,
        ];
        ([x, y, sx, sy].into_iter().all(f32::is_finite)
            && x >= 0.0
            && x < width
            && y >= 0.0
            && y < height
            && sx >= left
            && sx < left + width
            && sy >= top
            && sy < top + height
            && (sx - (left + x)).abs() <= 1.0
            && (sy - (top + y)).abs() <= 1.0)
            .then_some([sx, sy])
    }
}

fn state() -> Option<(Rc<Fixture>, Phase, bool)> {
    RUN.with(|run| {
        let run = run.try_borrow().ok()?;
        let run = run.as_ref()?;
        Some((Rc::clone(&run.fixture), run.phase, run.between))
    })
}

fn layout_generation(fixture: &Rc<Fixture>) -> Option<u64> {
    RUN.with(|run| {
        let run = run.try_borrow().ok()?;
        let run = run.as_ref()?;
        Rc::ptr_eq(fixture, &run.fixture).then_some(run.layout_generation)
    })
}

fn advance(fixture: &Rc<Fixture>, from: Phase, to: Phase) -> bool {
    RUN.with(|run| {
        let Ok(mut guard) = run.try_borrow_mut() else {
            return false;
        };
        let Some(run) = guard.as_mut() else {
            return false;
        };
        if !Rc::ptr_eq(fixture, &run.fixture) || run.phase != from {
            return false;
        }
        run.phase = to;
        if matches!(to, Phase::Down(_)) {
            run.between = false;
        }
        true
    })
}

fn fail(reason: &'static str) {
    if let Some((fixture, from, _)) = state()
        && from != Phase::Failed
        && advance(&fixture, from, Phase::Failed)
    {
        eprintln!("Split pointer: {reason}.");
    }
}

/// Called by the dedicated geometry runner after all original paint gates and
/// only for this separate experiment. Existing ordinary chrome stays drawn.
pub(super) fn start(
    window: &Window,
    button: &Button,
    tabs: Weak<Tabs>,
    project: Project,
    recovery_port: Option<u16>,
) -> bool {
    let start = (|| {
        if state().is_some() || !active(window) || button.id() != APPLY_ID {
            return None;
        }
        let set = tabs.upgrade()?.split_fixture_members(window)?;
        let [(a, left), (b, right)] = set.members;
        let members = [Member::read(a, left)?, Member::read(b, right)?];
        if a == b || members[0].browser.identifier() == members[1].browser.identifier() {
            return None;
        }
        let recovery = match recovery_port {
            Some(port) => Some(RecoveryDocuments {
                port,
                identities: [
                    super::split_geometry_fixture::recovery_document_identity(
                        &members[0].browser,
                        port,
                        false,
                    )?,
                    super::split_geometry_fixture::recovery_document_identity(
                        &members[1].browser,
                        port,
                        true,
                    )?,
                ],
            }),
            None => None,
        };
        let fixture = Rc::new(Fixture {
            tabs,
            window: window.clone(),
            button: button.clone(),
            deck: set.deck,
            members,
            project,
            recovery,
        });
        if !fixture.exact_button(button) {
            return None;
        }
        fixture.projection(Side::Left)?;
        fixture.members[0].browser.host()?.set_focus(1);
        if !fixture.focused(Side::Left) {
            return None;
        }
        RUN.with(|run| {
            *run.borrow_mut() = Some(Run {
                fixture: Rc::clone(&fixture),
                phase: Phase::LatePending,
                between: false,
                address_focused: false,
                layout_generation: 0,
            });
        });
        // A real posted Views request; not a simulated callback or pointer.
        fixture.members[1].view.request_focus();
        let mut verify = WitnessTask::new(Witness::Late);
        (post_task(ThreadId::UI, Some(&mut verify)) != 0).then_some(())
    })();
    if start.is_none() {
        fail("late-focus negative could not be armed");
    }
    start.is_some()
}

/// Only another exact physical Apply returns to the trusted starting owner.
pub(super) fn restore(window: &Window, button: &Button) -> bool {
    let restore = (|| {
        let (fixture, phase, _) = state()?;
        let next = match phase {
            Phase::LateObserved => Phase::Ready,
            Phase::Drained {
                release_time,
                generation,
            } if fixture.recovery_documents_match()
                && layout_generation(&fixture) == Some(generation) =>
            {
                Phase::Rearmed {
                    release_time,
                    generation,
                }
            }
            _ => return None,
        };
        if !same(&View::from(&fixture.window), &View::from(window)) || !fixture.exact_button(button)
        {
            return None;
        }
        fixture.projection(Side::Left)?;
        fixture.members[0].browser.host()?.set_focus(1);
        (fixture.focused(Side::Left)
            && (!matches!(next, Phase::Rearmed { .. })
                || (fixture.recovery_documents_match()
                    && fixture.projection(Side::Left).is_some()))
            && advance(&fixture, phase, next))
        .then_some(next)
    })();
    if matches!(restore, Some(Phase::Rearmed { .. })) {
        println!(
            "Split pointer recovery: physical Apply rearmed the settled layout and restored left focus."
        );
    } else if restore.is_some() {
        println!("Split pointer: left native owner restored for physical click.");
    } else {
        fail("left owner could not be restored");
    }
    restore.is_some()
}

fn verify_late() {
    let Some((fixture, phase @ Phase::LatePending, _)) = state() else {
        return;
    };
    if fixture.projection(Side::Left).is_none()
        || !fixture.focused(Side::Right)
        || !advance(&fixture, phase, Phase::LateObserved)
    {
        fail("actual late peer focus did not leave the address bar and selection unchanged");
        return;
    }
    println!("Split pointer: unrelated native peer focus left the toolbar on the left.");
}

const MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
const OTHER_BUTTONS: u32 = EventFlags::CEF_EVENTFLAG_RIGHT_MOUSE_BUTTON.0
    | EventFlags::CEF_EVENTFLAG_MIDDLE_MOUSE_BUTTON.0
    | EventFlags::CEF_EVENTFLAG_BACK_MOUSE_BUTTON.0
    | EventFlags::CEF_EVENTFLAG_FORWARD_MOUSE_BUTTON.0;
const OTHER_POINTER: u32 = EventFlags::CEF_EVENTFLAG_TOUCH_ACCESSIBILITY.0
    | EventFlags::CEF_EVENTFLAG_FROM_TOUCH.0
    | EventFlags::CEF_EVENTFLAG_RELATIVE_MOTION.0;
const LEFT_BUTTON: u32 = EventFlags::CEF_EVENTFLAG_LEFT_MOUSE_BUTTON.0;

fn observe_mouse(id: TabId, browser: &Browser, event: &MouseInputEvent) {
    let Some((fixture, phase, between)) = state() else {
        return;
    };
    if !matches!(
        phase,
        Phase::Ready
            | Phase::Rearmed { .. }
            | Phase::Down(_)
            | Phase::AwaitRevokedUp(_)
            | Phase::Up
            | Phase::RecoveryUp(_)
    ) {
        return;
    }
    let side = fixture.source(id, browser);
    let right = || {
        if side == Some(Side::Right) {
            fixture.right_position(event)
        } else {
            None
        }
    };
    match (phase, event.type_) {
        (Phase::Ready | Phase::Rearmed { .. }, MouseInputEventType::DOWN) => {
            let recovery_generation = if let Phase::Rearmed {
                release_time,
                generation,
            } = phase
            {
                if !fresh_down(
                    release_time,
                    generation,
                    event.timestamp,
                    layout_generation(&fixture),
                ) || !fixture.recovery_documents_match()
                {
                    fail("fresh recovery down did not match the settled generation");
                    return;
                }
                Some(generation)
            } else {
                if fixture.recovery.is_some() && !fixture.recovery_documents_match() {
                    fail("recovery source documents were not current at original down");
                    return;
                }
                None
            };
            let Some(screen) = right() else {
                fail("down was not in the exact right root widget");
                return;
            };
            if event.button != MouseButtonType::LEFT
                || event.pointer_type != PointerType::MOUSE
                || event.click_count != 1
                || event.timestamp <= 0
                || event.is_raw_movement_event != 0
                || event.modifiers & (MODIFIERS | OTHER_BUTTONS | OTHER_POINTER) != 0
                || event.modifiers & LEFT_BUTTON == 0
                || fixture.projection(Side::Left).is_none()
            {
                fail("down did not authenticate a plain left press with the existing left toolbar");
                return;
            }
            let right_focused = fixture.focused(Side::Right);
            if !right_focused && !fixture.focused(Side::Left) {
                fail("native focus was ambiguous at down");
                return;
            }
            let receipt = Receipt {
                pointer: event.pointer_id,
                time: event.timestamp,
                screen,
                right_focused_at_down: right_focused,
                recovery_generation,
            };
            if advance(&fixture, phase, Phase::Down(receipt)) {
                if recovery_generation.is_some() {
                    println!("Split pointer recovery: newer down kept the toolbar on the left.");
                } else {
                    println!(
                        "Split pointer: down witnessed while toolbar still belongs to the left."
                    );
                }
            }
        }
        (Phase::Down(receipt), MouseInputEventType::MOVE) => {
            if !right().is_some_and(|screen| receipt.stationary(screen)) {
                fail("motion fell outside the stationary-click experiment");
            }
        }
        (Phase::AwaitRevokedUp(receipt), MouseInputEventType::UP) => {
            let Some(generation) = layout_generation(&fixture).filter(|generation| *generation > 0)
            else {
                fail("revoked release had no newer layout generation");
                return;
            };
            if !exact_release(receipt, event, right())
                || fixture.projection(Side::Left).is_none()
                || !fixture.recovery_documents_match()
            {
                fail("revoked release did not match the exact settled fixture");
                return;
            }
            if advance(
                &fixture,
                phase,
                Phase::Drained {
                    release_time: event.timestamp,
                    generation,
                },
            ) {
                println!(
                    "Split pointer recovery: revoked release drained without a toolbar action."
                );
            }
        }
        (
            Phase::AwaitRevokedUp(_),
            MouseInputEventType::DOWN | MouseInputEventType::CONTEXT_MENU,
        )
        | (Phase::Rearmed { .. }, MouseInputEventType::UP) => {
            fail("crossed recovery gesture lacked a new press");
        }
        (Phase::Down(receipt), MouseInputEventType::UP) => {
            if !exact_release(receipt, event, right())
                || fixture.projection(Side::Left).is_none()
                || !fixture.focused(Side::Right)
                || (fixture.recovery.is_some()
                    && (receipt.recovery_generation.is_none()
                        || receipt.recovery_generation != layout_generation(&fixture)
                        || !fixture.recovery_documents_match()))
            {
                fail(
                    "release failed exact receipt, left toolbar, or right native focus verification",
                );
                return;
            }
            let up = if receipt.recovery_generation.is_some() {
                Phase::RecoveryUp(receipt)
            } else {
                Phase::Up
            };
            if !advance(&fixture, phase, up) {
                return;
            }
            eprintln!(
                "Split pointer: right focus at down={}; exact focus notice between down/up={between}.",
                receipt.right_focused_at_down
            );
            let mut publish = WitnessTask::new(Witness::Release(up));
            if post_task(ThreadId::UI, Some(&mut publish)) == 0 {
                fail("release projection could not be posted");
            }
        }
        (
            Phase::Down(_),
            MouseInputEventType::LEAVE
            | MouseInputEventType::DOWN
            | MouseInputEventType::CONTEXT_MENU,
        )
        | (Phase::Up | Phase::RecoveryUp(_), MouseInputEventType::DOWN | MouseInputEventType::UP) =>
        {
            fail("a second or ambiguous gesture invalidated the candidate");
        }
        _ => {}
    }
}

fn fresh_down(prior_release: i64, generation: u64, down: i64, current: Option<u64>) -> bool {
    prior_release > 0 && down > prior_release && generation > 0 && current == Some(generation)
}

fn exact_release(receipt: Receipt, event: &MouseInputEvent, screen: Option<[f32; 2]>) -> bool {
    event.button == MouseButtonType::LEFT
        && event.pointer_type == PointerType::MOUSE
        && event.is_raw_movement_event == 0
        && event.modifiers & (MODIFIERS | OTHER_BUTTONS | OTHER_POINTER | LEFT_BUTTON) == 0
        && screen.is_some_and(|screen| receipt.matches(event.pointer_id, event.timestamp, screen))
}

fn verify_release(expected: Phase) {
    let Some((fixture, phase, _)) = state() else {
        return;
    };
    if phase != expected {
        return;
    }
    let fresh = match phase {
        Phase::RecoveryUp(receipt) => {
            receipt.recovery_generation.is_some()
                && receipt.recovery_generation == layout_generation(&fixture)
                && fixture.recovery_documents_match()
        }
        Phase::Up => fixture.recovery.is_none(),
        _ => false,
    };
    if !fresh {
        fail("posted release did not authenticate the same live attempt");
        return;
    }
    let owner = fixture.members[0].id;
    let target = fixture.members[1].id;
    if fixture.projection(Side::Left).is_none()
        || !fixture.focused(Side::Right)
        || !fixture
            .tabs
            .upgrade()
            .is_some_and(|tabs| (fixture.project)(&tabs, &fixture.window, owner, target))
        || fixture.projection(Side::Right).is_none()
        || !fixture.focused(Side::Right)
        || (fixture.recovery.is_some() && !fixture.recovery_documents_match())
        || !advance(&fixture, phase, Phase::Right)
    {
        fail("the current release could not project the exact right owner");
        return;
    }
    if fixture.recovery.is_some() {
        println!(
            "Split pointer recovery: newer matched release projected the right native toolbar."
        );
    }
    println!("Split pointer: matched release projected the right native toolbar.");
}

fn report_focus(id: TabId, browser: &Browser) {
    let Some((fixture, _, _)) = state() else {
        return;
    };
    if fixture.source(id, browser) != Some(Side::Right) || !fixture.focused(Side::Right) {
        return;
    }
    let editor_return = RUN.with(|run| {
        let Ok(mut guard) = run.try_borrow_mut() else {
            return false;
        };
        let Some(run) = guard.as_mut() else {
            return false;
        };
        if !Rc::ptr_eq(&run.fixture, &fixture) {
            return false;
        }
        if matches!(run.phase, Phase::Down(_)) {
            // Order observation only: this callback cannot create or
            // accept a pointer receipt, or change the chrome owner.
            run.between = true;
        }
        run.phase == Phase::Right && run.address_focused
    });
    if editor_return && fixture.projection(Side::Right).is_some() {
        println!("Split pointer: native focus returned from address to right.");
    }
}

fn allow_key(
    id: TabId,
    browser: &Browser,
    event: &KeyboardInputEvent,
    context: &InputEventContext,
) -> bool {
    let Some((fixture, phase, _)) = state() else {
        return false;
    };
    let address_focused = RUN.with(|run| {
        run.try_borrow().ok().is_some_and(|run| {
            run.as_ref().is_some_and(|active| {
                Rc::ptr_eq(&active.fixture, &fixture) && active.address_focused
            })
        })
    });
    let key = event.windows_key_code;
    if !matches!(phase, Phase::Right | Phase::Verified)
        || !address_focused
        || fixture.source(id, browser) != Some(Side::Right)
        || fixture.projection(Side::Right).is_none()
        || !fixture.focused(Side::Right)
        || (fixture.recovery.is_some() && !fixture.recovery_documents_match())
        || context.focus_on_editable_field != 0
        || event.modifiers & (MODIFIERS | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0) != 0
    {
        return false;
    }
    match event.type_ {
        KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN if key == 75 && phase == Phase::Right => {
            if super::split_geometry_fixture::finish_focus_parent_gate()
                && advance(&fixture, phase, Phase::Verified)
            {
                println!("Split pointer: native key reached the confirmed right owner.");
                true
            } else {
                fail("native key could not finalize the no-remount guard");
                false
            }
        }
        KeyEventType::CHAR => key == 75 || key == 107,
        KeyEventType::KEYUP => key == 75,
        _ => false,
    }
}

/// Leave the real chrome visible, but fence its global accelerator dispatch
/// until the one exact release has been projected.
pub(super) fn blocks_accelerator(window: &Window, command: i32) -> bool {
    let Some((fixture, phase, _)) = state() else {
        return false;
    };
    if !same(&View::from(window), &View::from(&fixture.window)) {
        return false;
    }
    if command == FOCUS_ADDRESS
        && phase == Phase::Right
        && fixture.projection(Side::Right).is_some()
        && (fixture.recovery.is_none() || fixture.recovery_documents_match())
    {
        return false;
    }
    if command == FOCUS_ADDRESS
        && phase == Phase::LateObserved
        && fixture.projection(Side::Left).is_some()
        && fixture.focused(Side::Right)
    {
        println!("Split pointer: native chrome action fenced while peer focus was unrelated.");
    }
    true
}

/// Called only after the ordinary native Ctrl+L path has actually executed.
pub(super) fn note_address_focus(window: &Window) {
    let Some((fixture, Phase::Right, _)) = state() else {
        return;
    };
    let exact_address = || {
        let address = window.view_for_id(ADDRESS_ID)?.as_textfield()?;
        let focused = window.focused_view()?;
        (address.has_focus() != 0 && same(&focused, &View::from(&address))).then_some(())
    };
    if !same(&View::from(window), &View::from(&fixture.window))
        || fixture.projection(Side::Right).is_none()
        || exact_address().is_none()
        || (fixture.recovery.is_some() && !fixture.recovery_documents_match())
    {
        fail("the ordinary address action did not focus the right owner's native editor");
        return;
    }
    let witnessed = RUN.with(|state| {
        let Ok(mut guard) = state.try_borrow_mut() else {
            return false;
        };
        let Some(run) = guard.as_mut() else {
            return false;
        };
        if !Rc::ptr_eq(&run.fixture, &fixture) || run.phase != Phase::Right || run.address_focused {
            return false;
        }
        run.address_focused = true;
        true
    });
    if witnessed {
        println!("Split pointer: ordinary address action targeted the right owner.");
    }
}

/// Bounds are recoverable only in the separately armed test mode, and only
/// after discarding an original press. Close/deactivation use another path.
pub(super) fn note_bounds_changed(window: &Window) {
    let Some((fixture, phase, _)) = state() else {
        return;
    };
    if !same(&View::from(window), &View::from(&fixture.window)) {
        return;
    }
    if fixture.recovery.is_none() {
        invalidate_pending(window);
        return;
    }
    let verdict = match phase {
        Phase::Down(receipt) if receipt.recovery_generation.is_none() => Some(Some(receipt)),
        Phase::AwaitRevokedUp(_) => Some(None),
        Phase::Ready
        | Phase::Drained { .. }
        | Phase::Rearmed { .. }
        | Phase::Down(_)
        | Phase::RecoveryUp(_)
        | Phase::Up
        | Phase::Right => {
            fail("unexpected native layout change outside the original revoked press");
            return;
        }
        _ => None,
    };
    let Some(revoke) = verdict else {
        return;
    };
    let advanced = RUN.with(|run| {
        let Ok(mut run) = run.try_borrow_mut() else {
            return false;
        };
        let Some(run) = run.as_mut() else {
            return false;
        };
        if !Rc::ptr_eq(&run.fixture, &fixture) || run.phase != phase {
            return false;
        }
        let Some(next) = run.layout_generation.checked_add(1) else {
            return false;
        };
        run.layout_generation = next;
        if let Some(receipt) = revoke {
            run.phase = Phase::AwaitRevokedUp(receipt);
        }
        true
    });
    if !advanced {
        fail("could not advance the native recovery layout generation");
    } else if revoke.is_some() {
        println!("Split pointer recovery: native bounds revoked the original press.");
    }
}

pub(super) fn invalidate_pending(window: &Window) {
    let Some((fixture, phase, _)) = state() else {
        return;
    };
    if same(&View::from(window), &View::from(&fixture.window))
        && (matches!(phase, Phase::Ready | Phase::Down(_) | Phase::Up)
            || (fixture.recovery.is_some() && !matches!(phase, Phase::Verified | Phase::Failed)))
    {
        fail("native window/layout changed during the pending receipt");
    }
}

pub(super) fn participating(id: TabId) -> bool {
    state().is_some_and(|(fixture, _, _)| fixture.members.iter().any(|member| member.id == id))
}

pub(super) fn input_handler(id: TabId) -> Option<InputHandler> {
    participating(id).then(|| WitnessInput::new(id))
}

pub(super) fn focus_handler(id: TabId) -> Option<FocusHandler> {
    participating(id).then(|| WitnessFocus::new(id))
}

pub(super) fn retire() -> bool {
    RUN.with(|run| run.borrow_mut().take())
        .is_some_and(|run| run.phase == Phase::Verified)
}

#[derive(Clone, Copy)]
enum Witness {
    Late,
    Release(Phase),
}

wrap_task! {
    struct WitnessTask {
        witness: Witness,
    }

    impl Task {
        fn execute(&self) {
            match self.witness {
                Witness::Late => verify_late(),
                Witness::Release(phase) => verify_release(phase),
            }
        }
    }
}

wrap_focus_handler! {
    struct WitnessFocus {
        id: TabId,
    }

    impl FocusHandler {
        fn on_got_focus(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                report_focus(self.id, browser);
            }
        }
    }
}

wrap_input_handler! {
    struct WitnessInput {
        id: TabId,
    }

    impl InputHandler {
        fn on_pre_mouse_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&MouseInputEvent>,
        ) -> i32 {
            if let (Some(browser), Some(event)) = (browser, event) {
                observe_mouse(self.id, browser, event);
            }
            // Observe the real sequence without consuming or replaying it.
            0
        }

        fn on_pre_keyboard_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyboardInputEvent>,
            context: Option<&InputEventContext>,
            _shortcut: Option<&mut i32>,
        ) -> i32 {
            let (Some(browser), Some(event), Some(context)) = (browser, event, context) else {
                return 1;
            };
            i32::from(!allow_key(self.id, browser, event, context))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_down_requires_end_of_old_gesture_and_exact_new_layout() {
        assert!(fresh_down(120, 2, 121, Some(2)));
        assert!(!fresh_down(120, 2, 120, Some(2)));
        assert!(!fresh_down(120, 2, 119, Some(2)));
        assert!(!fresh_down(120, 2, 121, Some(1)));
        assert!(!fresh_down(120, 2, 121, Some(3)));
        assert!(!fresh_down(120, 0, 121, Some(0)));
        assert!(!fresh_down(120, 2, 121, None));
    }

    #[test]
    fn pointer_receipt_requires_order_identity_and_stationary_release() {
        let receipt = Receipt {
            pointer: 12,
            time: 100,
            screen: [772.0, 231.0],
            right_focused_at_down: false,
            recovery_generation: None,
        };
        assert!(receipt.matches(12, 110, [773.0, 231.0]));
        assert!(!receipt.matches(13, 110, [773.0, 231.0]));
        assert!(!receipt.matches(12, 100, [773.0, 231.0]));
        assert!(!receipt.matches(12, 99, [773.0, 231.0]));
        assert!(!receipt.matches(12, 110, [776.0, 231.0]));
        assert!(!receipt.matches(12, 110, [773.0, f32::NAN]));
    }
}
