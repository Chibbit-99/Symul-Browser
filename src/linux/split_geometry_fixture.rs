//! Dedicated synthetic geometry witness. No product split or focus routing.

use std::{
    cell::{Cell, RefCell},
    env, io,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;
use symul_layout::split_pair::{MIN_PANE_WIDTH, SPLIT_GUTTER, SplitPair, SplitProjection};

use super::{
    content_deck, navigation::ACTIVE_VIEW_ID, split_focus_fixture, split_pointer_fixture,
    tabs::Tabs,
};

const PORT_ENV: &str = "SYMUL_TEST_SPLIT_LOOPBACK_PORT";
const APPLY_BUTTON: i32 = 9_061;
const SPACER_ID: i32 = 9_062;
const SPACER_COLOR: u32 = 0xffcd50d8;
const LEADING_PATH: &str = "/symul-split-fixture-a";
const TRAILING_PATH: &str = "/symul-split-fixture-b";

#[derive(Clone, Copy)]
struct Gate {
    width: i32,
    panes: Option<(u32, u32)>,
}

const GATES: [Gate; 7] = [
    Gate {
        width: 1000,
        panes: Some((496, 496)),
    },
    Gate {
        width: 489,
        panes: Some((241, 240)),
    },
    Gate {
        width: 488,
        panes: Some((240, 240)),
    },
    Gate {
        width: 487,
        panes: None,
    },
    Gate {
        width: 320,
        panes: None,
    },
    Gate {
        width: 488,
        panes: Some((240, 240)),
    },
    Gate {
        width: 1000,
        panes: Some((496, 496)),
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Ready,
    Applying,
    GeometryDone,
    FocusStarted,
    NativeExited,
    NativeSurvivor,
    Failed,
    Verified,
}

#[derive(Clone, Copy)]
enum NativeCloseOrder {
    LeadingFirst,
    TrailingFirst,
}

impl NativeCloseOrder {
    fn survivor(self) -> usize {
        match self {
            Self::LeadingFirst => 1,
            Self::TrailingFirst => 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Primary {
    port: u16,
    pointer: bool,
    pointer_recovery: bool,
    native_order: Option<NativeCloseOrder>,
    attached: bool,
    closed: bool,
    verdict: Verdict,
}

#[derive(Clone, Copy)]
enum Phase {
    Off,
    Dispatching,
    Primary(Primary),
}

struct Progress {
    pair: SplitPair<TabId>,
    identities: [(TabId, i32); 2],
    next: usize,
    native: Option<NativeProof>,
}

struct NativeProof {
    views: [BrowserView; 2],
    documents: [(String, i64); 2],
    controls: Vec<View>,
}

/// Supplied by the read-only Tabs seam in existing creation/deck order.
pub(super) struct DeckMembers {
    pub(super) deck: Panel,
    pub(super) active: TabId,
    pub(super) members: [(TabId, BrowserView); 2],
}

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Off) };
    static PROGRESS: RefCell<Option<Progress>> = const { RefCell::new(None) };
    static TRACK_PARENTS: Cell<bool> = const { Cell::new(false) };
    static NATIVE_FENCE: Cell<bool> = const { Cell::new(false) };
    static PARENT_NOTIFICATIONS: Cell<u32> = const { Cell::new(0) };
}

pub(crate) enum Exit {
    Helper(i32),
    Verified,
    Failed,
}

impl Exit {
    pub(crate) fn status(&self) -> u8 {
        match self {
            Self::Helper(code) => u8::try_from(*code).unwrap_or(1),
            Self::Verified => 0,
            Self::Failed => 1,
        }
    }
}

pub(crate) fn run() -> Exit {
    if !PHASE.with(|phase| matches!(phase.get(), Phase::Off)) {
        return Exit::Failed;
    }
    // In-memory selection only. The shared entry dispatches CEF helpers before
    // the primary reads fixture input or creates any new control.
    PHASE.with(|phase| phase.set(Phase::Dispatching));
    let result = super::run();
    let phase = PHASE.with(|phase| phase.replace(Phase::Off));
    match (result, phase) {
        (Ok(code), Phase::Dispatching) => Exit::Helper(code),
        (
            Ok(0),
            Phase::Primary(Primary {
                attached: true,
                closed: true,
                verdict: Verdict::Verified,
                ..
            }),
        ) => Exit::Verified,
        _ => Exit::Failed,
    }
}

pub(super) fn prepare_primary() -> io::Result<bool> {
    PHASE.with(|phase| {
        match phase.get() {
            Phase::Off => return Ok(false),
            Phase::Dispatching => {}
            Phase::Primary(_) => return Err(input_error()),
        }
        if env::args_os().nth(1).is_some() {
            return Err(input_error());
        }
        let raw = env::var(PORT_ENV).map_err(|_| input_error())?;
        if raw.len() > 5 {
            return Err(input_error());
        }
        let port = raw.parse::<u16>().map_err(|_| input_error())?;
        if port == 0 || port.to_string() != raw {
            return Err(input_error());
        }
        let (pointer, pointer_recovery) = match env::var_os("SYMUL_TEST_SPLIT_POINTER") {
            None => (false, false),
            Some(value) if value == "1" => (true, false),
            Some(value) if value == "recover-bounds" => (true, true),
            _ => return Err(input_error()),
        };
        let native_order = match env::var_os("SYMUL_TEST_SPLIT_NATIVE_GEOMETRY") {
            None => None,
            Some(value) if value == "leading-first" && !pointer => {
                Some(NativeCloseOrder::LeadingFirst)
            }
            Some(value) if value == "trailing-first" && !pointer => {
                Some(NativeCloseOrder::TrailingFirst)
            }
            _ => return Err(input_error()),
        };
        phase.set(Phase::Primary(Primary {
            port,
            pointer,
            pointer_recovery,
            native_order,
            attached: false,
            closed: false,
            verdict: Verdict::Ready,
        }));
        Ok(true)
    })
}

fn input_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Invalid split geometry fixture setup",
    )
}

/// The nonempty equal preferred size avoids CEF's fallback to previous size.
pub(super) fn page_preferred_size() -> Option<Size> {
    if !PHASE.with(
        |phase| matches!(phase.get(), Phase::Primary(primary) if primary.native_order.is_none()),
    ) {
        return None;
    }
    Some(Size {
        width: i32::try_from(MIN_PANE_WIDTH).ok()?,
        height: 1,
    })
}

/// Wired only to BrowserView ViewDelegate parent events; no view access here.
pub(super) fn note_browser_parent_change() {
    if TRACK_PARENTS.with(Cell::get) {
        PARENT_NOTIFICATIONS.with(|count| count.set(count.get().saturating_add(1)));
    }
}

pub(super) fn attach(window: &Window, tabs: &Rc<Tabs>) -> bool {
    let mode = PHASE.with(Cell::get);
    let Phase::Primary(mut phase) = mode else {
        return matches!(mode, Phase::Off);
    };
    if phase.attached
        || phase.closed
        || currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.view_for_id(APPLY_BUTTON).is_some()
    {
        return false;
    }
    let Some(body) = tabs.split_fixture_body_anchor(window) else {
        return false;
    };
    let Some(index) = find_child(window, &body) else {
        return false;
    };
    let mut delegate = ApplyButton::new(Rc::downgrade(tabs));
    let caption = CefString::from("Apply fixture geometry");
    let Some(button) = label_button_create(Some(&mut delegate), Some(&caption)) else {
        return false;
    };
    button.set_id(APPLY_BUTTON);
    button.set_accessible_name(Some(&caption));
    button.set_focusable(1);
    let mut view = View::from(&button);
    window.add_child_view_at(Some(&mut view), index);
    if !child_is(window.child_view_at(index), &view)
        || !child_is(window.child_view_at(index + 1), &body)
    {
        return false;
    }
    phase.attached = true;
    PHASE.with(|state| state.set(Phase::Primary(phase)));
    true
}

/// Geometry-only mode has no authorized browser/toolbar action while paired.
pub(super) fn blocks_native_geometry_accelerator(window: &Window) -> bool {
    NATIVE_FENCE.with(Cell::get) && window.view_for_id(APPLY_BUTTON).is_some()
}

pub(super) fn note_window_destroyed() {
    if currently_on(ThreadId::UI) != 0 {
        TRACK_PARENTS.with(|track| track.set(false));
        NATIVE_FENCE.with(|state| state.set(false));
        PROGRESS.with(|state| *state.borrow_mut() = None);
        let focused = (if pointer_mode() {
            split_pointer_fixture::retire()
        } else {
            split_focus_fixture::retire()
        }) && PARENT_NOTIFICATIONS.with(Cell::get) == 0;
        PHASE.with(|state| {
            if let Phase::Primary(mut phase) = state.get()
                && phase.attached
            {
                if (phase.native_order.is_some() && phase.verdict == Verdict::NativeSurvivor)
                    || (phase.native_order.is_none()
                        && phase.verdict == Verdict::FocusStarted
                        && focused)
                {
                    phase.verdict = Verdict::Verified;
                }
                phase.closed = true;
                state.set(Phase::Primary(phase));
            }
        });
    }
}

fn same(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn child_is(found: Option<View>, expected: &View) -> bool {
    found.is_some_and(|view| same(&view, expected))
}

fn find_child(window: &Window, view: &View) -> Option<i32> {
    (0..window.child_view_count())
        .filter_map(|index| i32::try_from(index).ok())
        .find(|&index| child_is(window.child_view_at(index), view))
}

fn committed_fixture(browser: &Browser, expected: &str) -> Option<(Frame, i64)> {
    if browser.is_valid() == 0 || browser.is_loading() != 0 {
        return None;
    }
    let frame = browser.main_frame()?;
    let entry = browser.host()?.visible_navigation_entry()?;
    if frame.is_valid() == 0
        || frame.is_main() == 0
        || entry.is_valid() == 0
        || entry.http_status_code() != 200
        || entry.has_post_data() != 0
        || !exact_url(&frame.url(), expected)
        || !exact_url(&entry.url(), expected)
    {
        return None;
    }
    let completion = entry.completion_time().val;
    (completion > 0).then_some((frame, completion))
}

pub(super) fn recovery_document_identity(
    browser: &Browser,
    port: u16,
    right: bool,
) -> Option<(String, i64)> {
    let path = if right { TRAILING_PATH } else { LEADING_PATH };
    let expected = format!("http://127.0.0.1:{port}{path}");
    let (frame, completion) = committed_fixture(browser, &expected)?;
    let identifier = frame.identifier();
    let data: Option<&sys::_cef_string_utf16_t> = (&identifier).into();
    let units = data?.length;
    (0 < units && units <= 128).then(|| (CefString::from(&identifier).to_string(), completion))
}

fn exact_url(raw: &CefStringUserfree, expected: &str) -> bool {
    let data: Option<&sys::_cef_string_utf16_t> = raw.into();
    data.is_some_and(|data| data.length == expected.len())
        && CefString::from(raw).to_string() == expected
}

fn identities(window: &Window, members: &DeckMembers, port: u16) -> Option<[(TabId, i32); 2]> {
    let [(leading_id, leading), (trailing_id, trailing)] = &members.members;
    if leading_id == trailing_id
        || members.active != *leading_id
        || !child_is(window.view_for_id(ACTIVE_VIEW_ID), &View::from(leading))
        || trailing.id() != 0
    {
        return None;
    }
    for view in [leading, trailing] {
        if view.is_valid() == 0
            || view.is_attached() == 0
            || view.runtime_style() != RuntimeStyle::ALLOY
            || !same(&View::from(&view.window()?), &View::from(window))
        {
            return None;
        }
        let preferred = view.preferred_size();
        let native = PHASE.with(|phase| {
            matches!(phase.get(), Phase::Primary(primary) if primary.native_order.is_some())
        });
        if native {
            eprintln!(
                "Split native geometry: natural preferred size {}x{}.",
                preferred.width, preferred.height
            );
        } else if preferred.width != i32::try_from(MIN_PANE_WIDTH).ok()? || preferred.height != 1 {
            return None;
        }
    }
    let mut first = leading.browser()?;
    let second = trailing.browser()?;
    let leading_address = format!("http://127.0.0.1:{port}{LEADING_PATH}");
    let trailing_address = format!("http://127.0.0.1:{port}{TRAILING_PATH}");
    if committed_fixture(&first, &leading_address).is_none()
        || committed_fixture(&second, &trailing_address).is_none()
        || first.identifier() <= 0
        || second.identifier() <= 0
        || first.identifier() == second.identifier()
        || second.is_same(Some(&mut first)) != 0
    {
        return None;
    }
    Some([
        (*leading_id, first.identifier()),
        (*trailing_id, second.identifier()),
    ])
}

fn initial_progress(members: &DeckMembers, ids: [(TabId, i32); 2]) -> Option<Progress> {
    let deck = &members.deck;
    let [(leading, first), (trailing, second)] = &members.members;
    if deck.child_view_count() != 2
        || !child_is(deck.child_view_at(0), &View::from(first))
        || !child_is(deck.child_view_at(1), &View::from(second))
        || first.is_visible() == 0
        || second.is_visible() != 0
        || deck.child_view_at(0)?.id() == SPACER_ID
        || deck.child_view_at(1)?.id() == SPACER_ID
    {
        return None;
    }
    let mut pair = SplitPair::default();
    let live = |id| id == *leading || id == *trailing;
    if !pair.show_single(*leading, live) || !pair.pair_with(*trailing, live) {
        return None;
    }
    let layout = content_deck::layout(deck)?;
    let mut delegate = SpacerSizer::new();
    let gutter = panel_create(Some(&mut delegate))?;
    gutter.set_id(SPACER_ID);
    let mut view = View::from(&gutter);
    PARENT_NOTIFICATIONS.with(|count| count.set(0));
    TRACK_PARENTS.with(|track| track.set(true));
    // Only the synthetic spacer is added. Neither existing browser moves.
    deck.add_child_view_at(Some(&mut view), 1);
    if !child_is(deck.child_view_at(1), &view) || gutter.is_attached() == 0 {
        return None;
    }
    // Joining the widget can propagate OnThemeChanged and reset a background
    // installed before attachment. Verify the actual attached view's color.
    gutter.set_background_color(SPACER_COLOR);
    if gutter.background_color() != SPACER_COLOR {
        eprintln!(
            "Split fixture: attached spacer background was {:08x}.",
            gutter.background_color(),
        );
        return None;
    }
    layout.set_flex_for_view(Some(&mut view), 0);
    Some(Progress {
        pair,
        identities: ids,
        next: 0,
        native: None,
    })
}

fn rect_tuple(rect: &Rect) -> (i32, i32, i32, i32) {
    (rect.x, rect.y, rect.width, rect.height)
}

fn exact_rect(rect: Rect, x: i32, width: i32, height: i32) -> bool {
    rect_tuple(&rect) == (x, 0, width, height)
}

fn apply_projection(state: &Progress, members: &DeckMembers, gate: Gate) -> Option<()> {
    let deck = &members.deck;
    let [(leading_id, leading), (trailing_id, trailing)] = &members.members;
    let gutter = deck.child_view_at(1)?.as_panel()?;
    let color = gutter.background_color();
    eprintln!(
        "Split fixture: deck width={}, spacer preferred={}, background={color:08x}.",
        deck.bounds().width,
        gutter.preferred_size().width,
    );
    if deck.child_view_count() != 3
        || !child_is(deck.child_view_at(0), &View::from(leading))
        || !child_is(deck.child_view_at(2), &View::from(trailing))
        || gutter.id() != SPACER_ID
        || gutter.is_attached() == 0
        || color != SPACER_COLOR
        || gutter.preferred_size().width != i32::try_from(SPLIT_GUTTER).ok()?
    {
        return None;
    }
    let bounds = deck.bounds();
    if bounds.width != gate.width || bounds.height <= 0 {
        return None;
    }
    let width = u32::try_from(bounds.width).ok()?;
    match (state.pair.project(width), gate.panes) {
        (
            SplitProjection::Paired {
                leading: a,
                trailing: b,
                active,
                widths,
                ..
            },
            Some((l, r)),
        ) if a == *leading_id
            && b == *trailing_id
            && active == *leading_id
            && (widths.leading(), widths.gutter(), widths.trailing()) == (l, SPLIT_GUTTER, r) =>
        {
            let (l, gap, r) = (
                i32::try_from(l).ok()?,
                i32::try_from(SPLIT_GUTTER).ok()?,
                i32::try_from(r).ok()?,
            );
            leading.set_visible(1);
            gutter.set_visible(1);
            trailing.set_visible(1);
            deck.layout();
            let (a, gap_rect, b) = (leading.bounds(), gutter.bounds(), trailing.bounds());
            eprintln!(
                "Split fixture: paired native rects A={:?} gap={:?} B={:?}, drawn={}/{}/{}.",
                rect_tuple(&a),
                rect_tuple(&gap_rect),
                rect_tuple(&b),
                leading.is_drawn(),
                gutter.is_drawn(),
                trailing.is_drawn(),
            );
            (leading.is_drawn() != 0
                && gutter.is_drawn() != 0
                && trailing.is_drawn() != 0
                && exact_rect(a, 0, l, bounds.height)
                && exact_rect(gap_rect, l, gap, bounds.height)
                && exact_rect(b, l + gap, r, bounds.height))
            .then_some(())
        }
        (
            SplitProjection::Single {
                active,
                suspended: true,
            },
            None,
        ) if active == *leading_id => {
            leading.set_visible(1);
            gutter.set_visible(0);
            trailing.set_visible(0);
            deck.layout();
            let visible = leading.bounds();
            eprintln!(
                "Split fixture: suspended native rect A={:?}, drawn={}/{}/{}.",
                rect_tuple(&visible),
                leading.is_drawn(),
                gutter.is_drawn(),
                trailing.is_drawn(),
            );
            (leading.is_drawn() != 0
                && gutter.is_drawn() == 0
                && trailing.is_drawn() == 0
                && exact_rect(visible, 0, gate.width, bounds.height))
            .then_some(())
        }
        _ => None,
    }
}

fn verified_apply_window(button: &Button) -> Option<Window> {
    if currently_on(ThreadId::UI) == 0 || button.is_valid() == 0 {
        eprintln!("Split fixture: Apply is not a valid browser UI button.");
        return None;
    }
    let Some(window) = button.window() else {
        eprintln!("Split fixture: Apply does not own a native window.");
        return None;
    };
    if window.is_valid() == 0 {
        eprintln!("Split fixture: Apply native window is invalid.");
        return None;
    }
    let active = window.is_active() != 0;
    let closed = window.is_closed() != 0;
    let drawn = button.is_drawn() != 0;
    let attached = button.is_attached() != 0;
    let enabled = button.is_enabled() != 0;
    let correct_id = button.id() == APPLY_BUTTON;
    let actual = View::from(button);
    let direct = find_child(&window, &actual).is_some();
    let expected = window
        .view_for_id(APPLY_BUTTON)
        .and_then(|view| view.as_button());
    let typed = expected.is_some();
    let identity = expected.is_some_and(|expected| same(&actual, &View::from(&expected)));
    if !active || closed || !drawn || !attached || !enabled || !correct_id || !direct || !identity {
        eprintln!(
            "Split fixture: Apply ownership rejected: active={active}, closed={closed}, \
             drawn={drawn}, attached={attached}, enabled={enabled}, correct_id={correct_id}, \
             direct={direct}, typed={typed}, identity={identity}."
        );
        return None;
    }
    Some(window)
}

fn native_documents(members: &DeckMembers, port: u16) -> Option<[(String, i64); 2]> {
    Some([
        recovery_document_identity(&members.members[0].1.browser()?, port, false)?,
        recovery_document_identity(&members.members[1].1.browser()?, port, true)?,
    ])
}

fn native_proof(window: &Window, members: &DeckMembers, port: u16) -> Option<NativeProof> {
    let mut controls = Vec::new();
    for index in 0..window.child_view_count() {
        let view = window.child_view_at(i32::try_from(index).ok()?)?;
        if view.id() != APPLY_BUTTON && view.is_enabled() != 0 {
            controls.push(view);
        }
    }
    Some(NativeProof {
        views: [members.members[0].1.clone(), members.members[1].1.clone()],
        documents: native_documents(members, port)?,
        controls,
    })
}

fn native_still_same(proof: &NativeProof, members: &DeckMembers, port: u16) -> bool {
    proof
        .views
        .iter()
        .zip(&members.members)
        .all(|(expected, (_, live))| same(&View::from(expected), &View::from(live)))
        && native_documents(members, port).is_some_and(|live| live == proof.documents)
}

fn gate(tabs: &Tabs, button: &Button, port: u16) -> Option<bool> {
    let window = verified_apply_window(button)?;
    window.layout();
    let Some(members) = tabs.split_fixture_members(&window) else {
        eprintln!("Split fixture: Apply rejected by the live two-tab preflight.");
        return None;
    };
    let Some(ids) = identities(&window, &members, port) else {
        eprintln!("Split fixture: Apply rejected by the committed-document/identity preflight.");
        return None;
    };
    let native = PHASE.with(
        |phase| matches!(phase.get(), Phase::Primary(primary) if primary.native_order.is_some()),
    );
    let prior = PROGRESS.with(|progress| progress.borrow_mut().take());
    let index = prior.as_ref().map_or(0, |progress| progress.next);
    let plan = *GATES.get(index)?;
    let measured = members.deck.bounds().width;
    eprintln!(
        "Split fixture: gate {} expected {} px, measured {measured}.",
        index + 1,
        plan.width,
    );
    if measured != plan.width {
        return None;
    }
    let mut state = match prior {
        Some(prior) => prior,
        None => {
            let proof = if native {
                Some(native_proof(&window, &members, port)?)
            } else {
                None
            };
            if let Some(proof) = &proof {
                NATIVE_FENCE.with(|fence| fence.set(true));
                for view in &proof.controls {
                    view.set_enabled(0);
                }
            }
            let Some(mut progress) = initial_progress(&members, ids) else {
                eprintln!("Split fixture: Apply rejected while attaching the spacer.");
                return None;
            };
            progress.native = proof;
            progress
        }
    };
    if state.identities != ids
        || PARENT_NOTIFICATIONS.with(Cell::get) != 0
        || state
            .native
            .as_ref()
            .is_some_and(|proof| !native_still_same(proof, &members, port))
    {
        return None;
    }
    apply_projection(&state, &members, plan)?;
    if PARENT_NOTIFICATIONS.with(Cell::get) != 0
        || identities(&window, &members, port)? != ids
        || members.deck.bounds().width != plan.width
        || state
            .native
            .as_ref()
            .is_some_and(|proof| !native_still_same(proof, &members, port))
    {
        return None;
    }
    state.next += 1;
    let finished = state.next == GATES.len();
    PROGRESS.with(|progress| *progress.borrow_mut() = Some(state));
    Some(finished)
}

pub(super) fn finish_focus_parent_gate() -> bool {
    if PARENT_NOTIFICATIONS.with(Cell::get) != 0 {
        return false;
    }
    TRACK_PARENTS.with(|track| track.set(false));
    true
}

fn reveal_focus_pair(window: &Window, tabs: &Tabs) -> bool {
    let result = (|| {
        let Phase::Primary(phase) = PHASE.with(Cell::get) else {
            return None;
        };
        if phase.verdict != Verdict::FocusStarted || PARENT_NOTIFICATIONS.with(Cell::get) != 0 {
            return None;
        }
        let members = tabs.split_fixture_members(window)?;
        let body = tabs.split_fixture_body_anchor(window)?.as_panel()?;
        let body_view = View::from(&body);
        let deck_view = View::from(&members.deck);
        find_child(window, &body_view)?;
        // Keep exactly the rail and the existing deck in the browser body.
        // Do not disable the body itself: it now parents both BrowserViews.
        if body.child_view_count() != 2 || !same(&body.child_view_at(1)?, &deck_view) {
            return None;
        }
        let rail = body.child_view_at(0)?;
        if same(&rail, &deck_view) || !same(&rail.parent_view()?, &body_view) {
            return None;
        }
        let state = PROGRESS.with(|progress| progress.borrow_mut().take())?;
        if state.next != GATES.len()
            || identities(window, &members, phase.port)? != state.identities
        {
            return None;
        }
        apply_projection(&state, &members, GATES[GATES.len() - 1])?;
        PROGRESS.with(|progress| *progress.borrow_mut() = Some(state));
        // Disable the ordinary chrome only in this fixture, without hiding
        // anything or inheriting disabled state into either BrowserView.
        for index in (0..window.child_view_count()).filter_map(|index| i32::try_from(index).ok()) {
            if let Some(view) = window.child_view_at(index)
                && !same(&view, &body_view)
            {
                view.set_enabled(0);
            }
        }
        rail.set_enabled(0);
        (same(&tabs.split_fixture_body_anchor(window)?, &body_view)
            && body.is_enabled() != 0
            && members.deck.is_enabled() != 0
            && members
                .members
                .iter()
                .all(|(_, view)| view.is_enabled() != 0))
        .then_some(())
    })();
    result.is_some()
}

fn start_focus_phase(tabs: &Rc<Tabs>, button: &Button) -> bool {
    let result = (|| {
        let window = verified_apply_window(button)?;
        let members = tabs.split_fixture_members(&window)?;
        if members.deck.bounds().width != GATES[0].width
            || members.active != members.members[0].0
            || PARENT_NOTIFICATIONS.with(Cell::get) != 0
        {
            return None;
        }
        let spacer = members.deck.child_view_at(1)?;
        if spacer.id() != SPACER_ID {
            return None;
        }
        spacer.set_visible(0);
        members.members[1].1.set_visible(0);
        members.deck.layout();
        split_focus_fixture::start(&window, button, Rc::downgrade(tabs), reveal_focus_pair)
            .then_some(())
    })();
    result.is_some()
}

fn pointer_mode() -> bool {
    PHASE.with(|phase| matches!(phase.get(), Phase::Primary(p) if p.pointer))
}

fn start_pointer_phase(tabs: &Rc<Tabs>, button: &Button) -> bool {
    (|| {
        let Phase::Primary(primary) = PHASE.with(Cell::get) else {
            return None;
        };
        let window = verified_apply_window(button)?;
        let members = tabs.split_fixture_members(&window)?;
        identities(&window, &members, primary.port)?;
        (PARENT_NOTIFICATIONS.with(Cell::get) == 0
            && split_pointer_fixture::start(
                &window,
                button,
                Rc::downgrade(tabs),
                Tabs::split_fixture_project_pointer_owner,
                primary.pointer_recovery.then_some(primary.port),
            ))
        .then_some(())
    })()
    .is_some()
}

fn fail_focus_phase(button: &Button) {
    PHASE.with(|mode| {
        if let Phase::Primary(mut phase) = mode.get() {
            phase.verdict = Verdict::Failed;
            mode.set(Phase::Primary(phase));
        }
    });
    button.set_enabled(0);
}

fn exit_native_pair(tabs: &Tabs, button: &Button, port: u16) -> Option<()> {
    let window = verified_apply_window(button)?;
    let members = tabs.split_fixture_members(&window)?;
    let mut state = PROGRESS.with(|progress| progress.borrow_mut().take())?;
    let proof = state.native.as_ref()?;
    if state.next != GATES.len()
        || identities(&window, &members, port)? != state.identities
        || !native_still_same(proof, &members, port)
        || PARENT_NOTIFICATIONS.with(Cell::get) != 0
        || !state.pair.unpair()
    {
        return None;
    }
    let deck = &members.deck;
    let mut spacer = deck.child_view_at(1)?;
    if spacer.id() != SPACER_ID {
        return None;
    }
    members.members[1].1.set_visible(0);
    deck.remove_child_view(Some(&mut spacer));
    window.layout();
    let width = deck.bounds().width;
    if deck.child_view_count() != 2
        || !child_is(deck.child_view_at(0), &View::from(&members.members[0].1))
        || !child_is(deck.child_view_at(1), &View::from(&members.members[1].1))
        || !native_still_same(proof, &members, port)
        || PARENT_NOTIFICATIONS.with(Cell::get) != 0
        || !exact_rect(
            members.members[0].1.bounds(),
            0,
            width,
            deck.bounds().height,
        )
        || members.members[0].1.is_drawn() == 0
        || members.members[1].1.is_drawn() != 0
    {
        return None;
    }
    for view in &proof.controls {
        if !child_is(view.parent_view(), &View::from(&window)) {
            return None;
        }
        view.set_enabled(1);
    }
    if !finish_focus_parent_gate() {
        return None;
    }
    NATIVE_FENCE.with(|fence| fence.set(false));
    PROGRESS.with(|progress| *progress.borrow_mut() = Some(state));
    println!("Split native geometry: pair exited without a browser remount.");
    Some(())
}

fn attest_native_survivor(
    tabs: &Tabs,
    button: &Button,
    port: u16,
    order: NativeCloseOrder,
) -> Option<()> {
    let window = verified_apply_window(button)?;
    let (actual, browser_id) = tabs.normal_window_source()?;
    if !same(&View::from(&actual), &View::from(&window)) {
        return None;
    }
    let deck = tabs.split_fixture_deck(&window)?;
    let survivor = order.survivor();
    PROGRESS.with(|progress| {
        let progress = progress.try_borrow().ok()?;
        let state = progress.as_ref()?;
        let proof = state.native.as_ref()?;
        let (tab, expected_id) = state.identities[survivor];
        let live = window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()?;
        let bounds = deck.bounds();
        if browser_id != expected_id
            || !tabs.is_active(tab)
            || deck.child_view_count() != 1
            || !child_is(deck.child_view_at(0), &View::from(&live))
            || !same(&View::from(&live), &View::from(&proof.views[survivor]))
            || recovery_document_identity(&live.browser()?, port, survivor == 1)?
                != proof.documents[survivor]
            || !exact_rect(live.bounds(), 0, bounds.width, bounds.height)
        {
            return None;
        }
        Some(())
    })?;
    println!("Split native geometry: exact original survivor remained mounted.");
    Some(())
}

fn press(tabs: &Rc<Tabs>, button: &Button) {
    if currently_on(ThreadId::UI) == 0 || button.is_enabled() == 0 {
        return;
    }
    if let Phase::Primary(primary) = PHASE.with(Cell::get)
        && let Some(order) = primary.native_order
    {
        let result = match primary.verdict {
            Verdict::GeometryDone => {
                exit_native_pair(tabs, button, primary.port).map(|()| Verdict::NativeExited)
            }
            Verdict::NativeExited => attest_native_survivor(tabs, button, primary.port, order)
                .map(|()| Verdict::NativeSurvivor),
            _ => None,
        };
        if matches!(
            primary.verdict,
            Verdict::GeometryDone | Verdict::NativeExited
        ) {
            PHASE.with(|phase| {
                if let Phase::Primary(mut live) = phase.get()
                    && !live.closed
                    && live.verdict == primary.verdict
                {
                    live.verdict = result.unwrap_or(Verdict::Failed);
                    phase.set(Phase::Primary(live));
                }
            });
            if result.is_none() {
                button.set_enabled(0);
            }
            return;
        }
    }
    let restore_requested = PHASE.with(|mode| {
        matches!(mode.get(), Phase::Primary(p) if p.pointer && p.attached && !p.closed && p.verdict == Verdict::FocusStarted)
    });
    if restore_requested {
        if !verified_apply_window(button)
            .is_some_and(|window| split_pointer_fixture::restore(&window, button))
        {
            fail_focus_phase(button);
        }
        return;
    }
    let focus_requested = PHASE.with(|mode| {
        let Phase::Primary(mut phase) = mode.get() else {
            return false;
        };
        if !phase.attached || phase.closed || phase.verdict != Verdict::GeometryDone {
            return false;
        }
        phase.verdict = Verdict::FocusStarted;
        mode.set(Phase::Primary(phase));
        true
    });
    if focus_requested {
        let started = if pointer_mode() {
            start_pointer_phase(tabs, button)
        } else {
            start_focus_phase(tabs, button)
        };
        if !started {
            eprintln!("Split fixture: exact focus setup rejected.");
            fail_focus_phase(button);
        }
        return;
    }
    let port = PHASE.with(|mode| {
        let Phase::Primary(mut phase) = mode.get() else {
            return None;
        };
        if !phase.attached || phase.closed || phase.verdict != Verdict::Ready {
            return None;
        }
        phase.verdict = Verdict::Applying;
        mode.set(Phase::Primary(phase));
        Some(phase.port)
    });
    let Some(port) = port else {
        return;
    };
    let result = gate(tabs, button, port);
    eprintln!(
        "Split fixture: native Apply gate {}.",
        if result.is_some() {
            "passed"
        } else {
            "rejected"
        },
    );
    PHASE.with(|mode| {
        let Phase::Primary(mut phase) = mode.get() else {
            return;
        };
        if phase.closed || phase.verdict != Verdict::Applying {
            return;
        }
        phase.verdict = match result {
            Some(false) => Verdict::Ready,
            Some(true) => Verdict::GeometryDone,
            None => Verdict::Failed,
        };
        mode.set(Phase::Primary(phase));
        if phase.verdict == Verdict::Failed {
            TRACK_PARENTS.with(|track| track.set(false));
            button.set_enabled(0);
        }
    });
}

wrap_panel_delegate! {
    struct SpacerSizer {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: i32::try_from(SPLIT_GUTTER).unwrap_or_default(),
                height: 1,
            }
        }
        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(SPACER_COLOR);
            }
        }
    }

    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct ApplyButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 200, height: 30 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            eprintln!(
                "Split fixture: Apply delegate received at button {:?}.",
                rect_tuple(&button.bounds()),
            );
            if let Some(tabs) = self.tabs.upgrade() {
                press(&tabs, button);
            }
        }
    }
}

#[test]
fn dedicated_split_codes_do_not_run_cef() {
    let _: fn() -> Exit = run;
    assert_eq!(Exit::Helper(7).status(), 7);
    assert_eq!(Exit::Verified.status(), 0);
    assert_eq!(Exit::Failed.status(), 1);
}
