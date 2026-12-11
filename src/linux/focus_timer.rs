//! Owned native focus timer. Delayed CEF work carries no native/Rc handles.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU64,
    rc::{Rc, Weak},
    time::Instant,
};

use cef::*;
use symul_portable::focus_timer::{
    CustomMinutes, FocusTimer, Observation, Preset, Receipt, Round, RoundCadence, RoundEnd,
    RoundPhase, State, View as TimerView,
};

use super::{
    appearance::ChromeAppearance,
    tabs::Tabs,
    window_lifetime::WindowId,
    window_lifetime_host::{OwnedWindows, inconsistent},
};

pub(super) const MENU_WIDTH: i32 = 112;
pub(super) const CLIENT_MIN: i32 = 432;
// The existing 412px Ready row plus two 64px buttons and two 6px gaps.
const PRESET_CLIENT_MIN: i32 = 560;
// The 15-minute preset gets its own slot without displacing either existing preset.
const ALL_PRESETS_CLIENT_MIN: i32 = 632;
// The 622px Ready row with all three presets, plus an 86px slot and a 6px gap.
const ROUNDS_CLIENT_MIN: i32 = 716;
const ROUND_WIDTH: i32 = 86;
const SHORT_ROUND_WIDTH: i32 = 106;
// The standard Ready row is unchanged; append one short-cadence slot.
const SHORT_ROUNDS_CLIENT_MIN: i32 = ROUNDS_CLIENT_MIN + 6 + SHORT_ROUND_WIDTH;
const CUSTOM_CLIENT_MIN: i32 = 960;
const PRESETS: [Preset; 3] = [Preset::ShortBreak, Preset::Focus15, Preset::DeepFocus];
const MENU_BUTTON: i32 = 9020;
const PANEL: i32 = 9021;
const START: i32 = 9022;
const STOP: i32 = 9023;
const DONE: i32 = 9024;
const PAUSE: i32 = 9025;
const RESUME: i32 = 9026;
const SHORT_BREAK: i32 = 9027;
const DEEP_FOCUS: i32 = 9028;
const FOCUS_15: i32 = 9029;
const RESTART: i32 = 9030;
const ROUNDS_START: i32 = 9031;
const ROUNDS_END: i32 = 9032;
const ROUNDS_BREAK: i32 = 9033;
const ROUNDS_FOCUS: i32 = 9034;
const SHORT_ROUNDS_START: i32 = 9035;
const CUSTOM_OPEN: i32 = 9036;
const CUSTOM_LESS: i32 = 9037;
const CUSTOM_MORE: i32 = 9038;
const CUSTOM_START: i32 = 9039;
const CUSTOM_CANCEL: i32 = 9040;
const STATUS_WIDTH: i32 = 188;
const ACTIVE_STATUS_WIDTH: i32 = 117;
const ROW_HEIGHT: i32 = 30;
const SAMPLE_MS: i64 = 1000;

thread_local! {
    // Reuse the application's live owner registry. Nothing here retains
    // a window, registers timer state, or keeps a browser process alive.
    static OWNERS: RefCell<Weak<OwnedWindows>> = const { RefCell::new(Weak::new()) };
}

pub(super) struct OwnerRouting(Weak<OwnedWindows>);

pub(super) fn install_routing(owners: &Rc<OwnedWindows>) -> OwnerRouting {
    let weak = Rc::downgrade(owners);
    OWNERS.with(|current| {
        let mut current = current.borrow_mut();
        if current.upgrade().is_some() {
            inconsistent("focus timer routing already installed");
        }
        *current = weak.clone();
    });
    OwnerRouting(weak)
}

impl Drop for OwnerRouting {
    fn drop(&mut self) {
        let _ = OWNERS.try_with(|current| {
            let mut current = current.borrow_mut();
            if current.ptr_eq(&self.0) {
                *current = Weak::new();
            }
        });
    }
}

fn owned_tabs(id: WindowId) -> Option<Rc<Tabs>> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    let owners = OWNERS
        .try_with(|current| current.try_borrow().ok()?.upgrade())
        .ok()??;
    let live = owners.try_borrow().ok()?;
    live.get(&id).cloned()
}

pub(super) fn fits_width(width: i32) -> bool {
    width >= CLIENT_MIN
}

pub(super) fn fits(window: &Window) -> bool {
    window.is_valid() != 0
        && window.is_closed() == 0
        && fits_width(window.client_area_bounds_in_screen().width)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pulse {
    ticket: u64,
    presentation: u64,
    state: Receipt,
}

#[derive(Default)]
struct WakeQueue {
    ticket: Cell<u64>,
    pending: Cell<Option<Pulse>>,
}

impl WakeQueue {
    fn arm(&self, presentation: u64, state: Receipt) -> Option<Pulse> {
        if self.pending.get().is_some() {
            return None;
        }
        let ticket = self.ticket.get().checked_add(1)?;
        let pulse = Pulse {
            ticket,
            presentation,
            state,
        };
        self.ticket.set(ticket);
        self.pending.set(Some(pulse));
        Some(pulse)
    }

    fn receive(&self, pulse: Pulse) -> bool {
        if self.pending.get() != Some(pulse) {
            return false;
        }
        self.pending.set(None);
        true
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CustomAction {
    Open,
    Less,
    More,
    Start,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CustomStamp {
    serial: u64,
    presentation: u64,
    receipt: Receipt,
}

struct CustomView {
    stamp: CustomStamp,
    minutes: Option<CustomMinutes>,
    row: Panel,
    buttons: Vec<(CustomAction, LabelButton)>,
}

#[derive(Default)]
struct CustomUi {
    serial: Cell<u64>,
    invalidated: Cell<bool>,
    syncing: Cell<bool>,
    view: RefCell<Option<CustomView>>,
}

struct CustomProjection<'a>(&'a Cell<bool>);

impl Drop for CustomProjection<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

pub(super) struct FocusPanel {
    owner: WindowId,
    origin: Instant,
    model: RefCell<FocusTimer>,
    presentation: Cell<u64>,
    shown: Cell<Option<Receipt>>,
    wake: WakeQueue,
    optional_layout_queued: Cell<Option<u64>>,
    panel: Panel,
    status: LabelButton,
    status_width: Rc<Cell<i32>>,
    theme_dirty: Rc<Cell<bool>>,
    start: LabelButton,
    pause: LabelButton,
    resume: LabelButton,
    stop: LabelButton,
    done: LabelButton,
    restart: LabelButton,
    presets: [LabelButton; PRESETS.len()],
    rounds: [LabelButton; ROUND_ACTIONS.len()],
    custom: CustomUi,
    appearance: ChromeAppearance,
}

impl FocusPanel {
    pub(super) fn build(
        tabs: Weak<Tabs>,
        owner: WindowId,
        appearance: ChromeAppearance,
    ) -> Option<Self> {
        let id = u64::try_from(owner.native_view_id()?).ok()?;
        let model = FocusTimer::new(NonZeroU64::new(id)?);
        let theme_dirty = Rc::new(Cell::new(true));
        let mut theme = FocusTheme::new(Rc::clone(&theme_dirty), owner);
        let panel = panel_create(Some(&mut theme))?;
        panel.set_id(PANEL);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                top: 4,
                left: 8,
                bottom: 4,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let status_width = Rc::new(Cell::new(STATUS_WIDTH));
        let mut status_delegate = TimerStatus::new(Rc::clone(&status_width));
        let status = label_button_create(
            Some(&mut status_delegate),
            Some(&CefString::from("Focus timer")),
        )?;
        status.set_focusable(0);
        status.set_enabled(0);
        status.set_horizontal_alignment(HorizontalAlignment::LEFT);
        let start = control(
            &tabs,
            Action::Start,
            START,
            "Start",
            "Start a 25-minute focus timer",
            65,
        )?;
        let pause = control(
            &tabs,
            Action::Pause,
            PAUSE,
            "Pause",
            "Pause the focus timer",
            65,
        )?;
        let resume = control(
            &tabs,
            Action::Resume,
            RESUME,
            "Resume",
            "Resume the focus timer",
            65,
        )?;
        pause.set_visible(0);
        resume.set_visible(0);
        let stop = control(
            &tabs,
            Action::Stop,
            STOP,
            "Stop",
            "Stop and reset the focus timer",
            60,
        )?;
        let done = control(
            &tabs,
            Action::Done,
            DONE,
            "Done",
            "Hide the focus timer",
            65,
        )?;
        let restart = control(
            &tabs,
            Action::Restart,
            RESTART,
            "Restart",
            "Restart the paused timer at its originally selected duration",
            74,
        )?;
        restart.set_enabled(0);
        restart.set_visible(0);
        for button in [&status, &start, &pause, &resume, &stop, &done, &restart] {
            panel.add_child_view(Some(&mut View::from(button)));
        }
        let presets = [
            control(
                &tabs,
                Action::Preset(Preset::ShortBreak),
                SHORT_BREAK,
                "5 min",
                "Start a five-minute break",
                64,
            )?,
            control(
                &tabs,
                Action::Preset(Preset::Focus15),
                FOCUS_15,
                "15 min",
                "Start a 15-minute focus timer",
                64,
            )?,
            control(
                &tabs,
                Action::Preset(Preset::DeepFocus),
                DEEP_FOCUS,
                "50 min",
                "Start a 50-minute focus timer",
                64,
            )?,
        ];
        for button in &presets {
            button.set_enabled(0);
            button.set_visible(0);
            panel.add_child_view(Some(&mut View::from(button)));
        }
        // Each role gets its own native object. An End phase release cannot be
        // reinterpreted as Start break or Next focus after a repaint.
        let rounds = [
            round_control(
                &tabs,
                RoundAction::Start,
                ROUNDS_START,
                "Rounds",
                "Start a 25-minute focus and 5-minute break cycle",
            )?,
            round_control(
                &tabs,
                RoundAction::End,
                ROUNDS_END,
                "End early",
                "End the current phase early without starting another",
            )?,
            round_control(
                &tabs,
                RoundAction::Break,
                ROUNDS_BREAK,
                "Start break",
                "Start the five-minute break",
            )?,
            round_control(
                &tabs,
                RoundAction::Focus,
                ROUNDS_FOCUS,
                "Next focus",
                "Start the next 25-minute focus period",
            )?,
            round_control(
                &tabs,
                RoundAction::StartShort,
                SHORT_ROUNDS_START,
                "15/5 rounds",
                "Start a 15-minute focus and 5-minute break cycle",
            )?,
        ];
        for button in &rounds {
            button.set_enabled(0);
            button.set_visible(0);
            panel.add_child_view(Some(&mut View::from(button)));
        }
        panel.set_visible(0);
        Some(Self {
            owner,
            origin: Instant::now(),
            model: RefCell::new(model),
            presentation: Cell::new(0),
            shown: Cell::new(None),
            wake: WakeQueue::default(),
            optional_layout_queued: Cell::new(None),
            panel,
            status,
            status_width,
            theme_dirty,
            start,
            pause,
            resume,
            stop,
            done,
            restart,
            presets,
            rounds,
            custom: CustomUi::default(),
            appearance,
        })
    }

    pub(super) fn attach_before(&self, window: &Window, deck: &View) -> bool {
        if !fits(window) || window.view_for_id(PANEL).is_some() || self.panel.is_attached() != 0 {
            return false;
        }
        let Some(index) = (0..window.child_view_count())
            .filter_map(|index| i32::try_from(index).ok())
            .find(|&index| {
                window
                    .child_view_at(index)
                    .is_some_and(|child| same(&child, deck))
            })
        else {
            return false;
        };
        window.add_child_view_at(Some(&mut View::from(&self.panel)), index);
        self.registered(window)
    }

    pub(super) fn remove_if_attached(&self, window: &Window) {
        if self.registered(window) {
            window.remove_child_view(Some(&mut View::from(&self.panel)));
        }
    }

    fn registered(&self, window: &Window) -> bool {
        window.is_valid() != 0
            && window.is_closed() == 0
            && window
                .view_for_id(PANEL)
                .is_some_and(|view| same(&view, &View::from(&self.panel)))
            && self
                .panel
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(window)))
    }

    fn matches_owner(&self, tabs: &Tabs, window: &Window) -> bool {
        fits(window)
            && self.registered(window)
            && tabs.focus_timer_owner(window) == Some(self.owner)
    }

    pub(super) fn show(&self, tabs: &Tabs, window: &Window) -> bool {
        if !self.matches_owner(tabs, window) {
            return false;
        }
        let Some(presentation) = self.presentation.get().checked_add(1) else {
            return false;
        };
        self.presentation.set(presentation);
        self.panel.set_visible(1);
        if !self.sample_and_paint(window, false) {
            self.hide(window);
            return false;
        }
        window.layout();
        if !self.can_update(tabs, window) {
            self.hide(window);
            return false;
        }
        self.focus_command();
        if self.can_update(tabs, window) {
            self.arm();
            true
        } else {
            self.hide(window);
            false
        }
    }

    pub(super) fn has_command_focus(&self) -> bool {
        [
            &self.status,
            &self.start,
            &self.pause,
            &self.resume,
            &self.stop,
            &self.done,
            &self.restart,
        ]
        .into_iter()
        .chain(self.presets.iter())
        .chain(self.rounds.iter())
        .any(|control| control.has_focus() != 0)
            || self.custom.view.try_borrow().is_ok_and(|mounted| {
                mounted.as_ref().is_some_and(|mounted| {
                    mounted
                        .buttons
                        .iter()
                        .any(|(_, control)| control.has_focus() != 0)
                })
            })
    }

    pub(super) fn hide(&self, window: &Window) -> bool {
        if !self.registered(window) || self.panel.is_visible() == 0 {
            return false;
        }
        // Hide invalidates rendering without creating a second pending task.
        self.shown.set(None);
        self.optional_layout_queued.set(None);
        self.retire_custom();
        self.panel.set_visible(0);
        let empty = CefString::from("");
        self.status.set_text(Some(&empty));
        self.status.set_accessible_name(Some(&empty));
        window.layout();
        true
    }

    fn can_update(&self, tabs: &Tabs, window: &Window) -> bool {
        self.matches_owner(tabs, window)
            && self.panel.is_visible() != 0
            && self.panel.is_drawn() != 0
    }

    fn invoke(&self, tabs: &Tabs, window: &Window, pressed: &Button, action: Action) -> bool {
        if self.custom_draft().is_some() && action != Action::Done {
            return false;
        }
        let expected = match action {
            Action::Start => &self.start,
            Action::Preset(Preset::ShortBreak) => &self.presets[0],
            Action::Preset(Preset::Focus15) => &self.presets[1],
            Action::Preset(Preset::DeepFocus) => &self.presets[2],
            Action::Pause => &self.pause,
            Action::Resume => &self.resume,
            Action::Restart => &self.restart,
            Action::Round(action) => &self.rounds[action.index()],
            Action::Stop => &self.stop,
            Action::Done => &self.done,
            Action::Menu => return false,
        };
        let owns_press = || {
            self.can_update(tabs, window)
                && exact_control(window, expected, pressed)
                && pressed
                    .parent_view()
                    .is_some_and(|parent| same(&parent, &View::from(&self.panel)))
        };
        if !owns_press() {
            return false;
        }
        let presentation = self.presentation.get();
        let shown = self.shown.get();
        if matches!(
            action,
            Action::Preset(_) | Action::Restart | Action::Round(_)
        ) {
            let eligible = || {
                let (current, round) = {
                    let timer = self.model.borrow();
                    (timer.view(), timer.round())
                };
                shown == Some(current.receipt)
                    && match action {
                        Action::Preset(preset) => {
                            self.preset_fits(window, preset)
                                && self.start.is_enabled() != 0
                                && matches!(current.state, State::Ready | State::Finished)
                        }
                        Action::Restart => {
                            window.is_active() != 0
                                && restart_fits(self.preset_width(window), current.state)
                        }
                        Action::Round(action) => {
                            window.is_active() != 0
                                && round_control_available(
                                    self.preset_width(window),
                                    current.state,
                                    round,
                                    action,
                                )
                        }
                        _ => false,
                    }
            };
            if !eligible() {
                return false;
            }
            // A held key must not fall through to another action when the
            // pressed optional control disappears after the transition.
            if pressed.has_focus() != 0 && !self.focus_inert_status() {
                return false;
            }
            if !owns_press()
                || self.presentation.get() != presentation
                || self.shown.get() != shown
                || !eligible()
            {
                return false;
            }
        }
        if action == Action::Done {
            return self.hide(window);
        }
        let Some(receipt) = shown else {
            return false;
        };
        let now = self.origin.elapsed();
        {
            let mut timer = self.model.borrow_mut();
            let changed = match action {
                Action::Start => timer.start(receipt, now),
                Action::Preset(preset) => timer.start_preset(receipt, now, preset),
                Action::Pause => timer.pause(receipt, now),
                Action::Resume => timer.resume(receipt, now),
                Action::Restart => timer.restart_paused(receipt, now),
                Action::Round(RoundAction::Start) => timer.start_rounds(receipt, now),
                Action::Round(RoundAction::StartShort) => {
                    timer.start_rounds_with_cadence(receipt, now, RoundCadence::Short)
                }
                Action::Round(RoundAction::End) => timer.end_round_early(receipt, now),
                Action::Round(RoundAction::Break) => {
                    timer.advance_round(receipt, now, RoundPhase::Break)
                }
                Action::Round(RoundAction::Focus) => {
                    timer.advance_round(receipt, now, RoundPhase::Focus)
                }
                Action::Stop => timer.stop(receipt, now),
                Action::Done | Action::Menu => return false,
            };
            if changed.is_err() {
                return false;
            }
        }
        self.paint(window);
        if self.can_update(tabs, window) {
            // Pause and Resume stay attached and keep their own focus. A
            // repeat must not become the opposite action (or Stop).
            if matches!(action, Action::Start | Action::Stop) {
                self.focus_command();
            }
            self.arm();
        }
        false
    }

    fn sample_and_paint(&self, window: &Window, from_live_tick: bool) -> bool {
        let (observation, view, round) = {
            let mut timer = self.model.borrow_mut();
            let receipt = timer.view().receipt;
            let Ok(observation) = timer.observe(receipt, self.origin.elapsed()) else {
                return false;
            };
            (observation, timer.view(), timer.round())
        };
        // The tick dispatcher already checked ownership, the running model
        // receipt, and the exact presentation before sampling. A display
        // update must not restyle or refocus those registered controls.
        if from_live_tick
            && same_running_sample(observation, self.shown.get(), view)
            && !self.theme_dirty.get()
            && self.layout_matches(true)
        {
            self.paint_status(view.state, true, round);
        } else {
            self.paint(window);
        }
        true
    }

    fn layout_matches(&self, active: bool) -> bool {
        let width = if active {
            ACTIVE_STATUS_WIDTH
        } else {
            STATUS_WIDTH
        };
        self.status_width.get() == width
            && (self.start.is_visible() == 0) == active
            && (self.pause.is_visible() != 0) == active
            && (self.resume.is_visible() != 0) == active
    }

    fn paint_status(&self, state: State, active_layout: bool, round: Option<Round>) {
        let caption = if let Some(minutes) = self.custom_draft() {
            format!("Custom: {} min", minutes.minutes())
        } else {
            round.map_or_else(
                || caption(state, active_layout),
                |round| round_caption(state, round),
            )
        };
        self.status
            .set_text(Some(&CefString::from(caption.as_str())));
        let name = if active_layout {
            let paused = if round.is_some() && matches!(state, State::Paused { .. }) {
                ", paused"
            } else {
                ""
            };
            format!("Focus timer: {caption}{paused}")
        } else {
            caption
        };
        self.status
            .set_accessible_name(Some(&CefString::from(name.as_str())));
    }

    fn paint(&self, window: &Window) {
        // A native theme notification during the pass must stay dirty for
        // the next owned update; don't clear the signal after native calls.
        self.theme_dirty.set(false);
        let (view, round) = {
            let model = self.model.borrow();
            (model.view(), model.round())
        };
        let running = matches!(view.state, State::Running { .. });
        let paused = matches!(view.state, State::Paused { .. });
        let mut active_layout = running || paused;
        if !active_layout && (self.pause.has_focus() != 0 || self.resume.has_focus() != 0) {
            // At natural expiry, retire the focused action only after moving
            // to a non-command control. Held Return cannot restart the timer.
            self.status.set_enabled(1);
            self.status.set_focusable(1);
            self.status.request_focus();
            if self.status.has_focus() == 0 {
                self.status.set_focusable(0);
                self.status.set_enabled(0);
                // Keep each inactive action inert until a new presentation.
                active_layout = true;
            }
        }
        let layout_changed = !self.layout_matches(active_layout);
        if layout_changed {
            self.status_width.set(if active_layout {
                ACTIVE_STATUS_WIDTH
            } else {
                STATUS_WIDTH
            });
            self.status.invalidate_layout();
            self.start.set_visible(i32::from(!active_layout));
            self.pause.set_visible(i32::from(active_layout));
            self.resume.set_visible(i32::from(active_layout));
        }
        let custom_changed = self.sync_custom(window);
        self.paint_status(view.state, active_layout, round);
        if let Some(round) = round {
            let name = CefString::from(
                format!(
                    "Start the next {}-minute focus period",
                    round.cadence.focus_minutes()
                )
                .as_str(),
            );
            let next = &self.rounds[RoundAction::Focus.index()];
            next.set_accessible_name(Some(&name));
            next.set_tooltip_text(Some(&name));
        }
        self.start.set_enabled(i32::from(
            !active_layout && round.is_none() && self.custom_draft().is_none(),
        ));
        self.stop.set_enabled(i32::from(view.state != State::Ready));
        self.appearance.apply_tab_strip(&self.panel);
        for control in [
            &self.status,
            &self.start,
            &self.pause,
            &self.resume,
            &self.stop,
            &self.done,
            &self.restart,
        ] {
            self.appearance.apply_tab(control, false);
        }
        let custom_buttons = self.custom.view.borrow().as_ref().map(|view| {
            view.buttons
                .iter()
                .map(|(_, button)| button.clone())
                .collect::<Vec<_>>()
        });
        if let Some(buttons) = custom_buttons {
            for button in buttons {
                self.appearance.apply_tab(&button, false);
            }
        }
        let light = ((self.panel.background_color() >> 16) & 0xff) >= 128;
        let foreground = if light { 0xff252138 } else { 0xfff3effe };
        let inactive = if light { 0xff5b5369 } else { 0xffb6aec4 };
        self.status
            .set_text_color(ButtonState::DISABLED, foreground);
        self.status.set_enabled_text_colors(foreground);
        present_progress_action(
            &self.pause,
            "Pause",
            running,
            if paused { "Paused" } else { "Ended" },
            inactive,
        );
        present_progress_action(
            &self.resume,
            "Resume",
            paused,
            if running { "Running" } else { "Ended" },
            inactive,
        );
        self.shown.set(Some(view.receipt));
        let optional_changed = self.sync_optional_controls(window);
        if layout_changed || optional_changed || custom_changed {
            window.layout();
        }
    }

    fn focus_inert_status(&self) -> bool {
        self.status.set_enabled(1);
        self.status.set_focusable(1);
        self.status.request_focus();
        if self.status.has_focus() != 0 {
            return true;
        }
        self.status.set_focusable(0);
        self.status.set_enabled(0);
        false
    }

    fn has_custom_view(&self) -> bool {
        self.custom
            .view
            .try_borrow()
            .is_ok_and(|slot| slot.is_some())
    }

    fn custom_draft(&self) -> Option<CustomMinutes> {
        self.custom.view.try_borrow().ok()?.as_ref()?.minutes
    }

    fn custom_eligible(&self, width: i32) -> bool {
        width >= CUSTOM_CLIENT_MIN
            && self.model.try_borrow().is_ok_and(|model| {
                model.round().is_none()
                    && matches!(model.view().state, State::Ready | State::Finished)
            })
    }

    fn custom_needs_sync(&self, width: i32) -> bool {
        !self.custom.syncing.get()
            && (self.custom.invalidated.get()
                || self.has_custom_view() != self.custom_eligible(width))
    }

    fn retire_custom(&self) -> bool {
        let Some(view) = self.custom.view.borrow_mut().take() else {
            return false;
        };
        view.row.set_visible(0);
        for (_, button) in view.buttons {
            button.set_enabled(0);
        }
        if view
            .row
            .parent_view()
            .is_some_and(|parent| same(&parent, &View::from(&self.panel)))
        {
            self.panel
                .remove_child_view(Some(&mut View::from(&view.row)));
        }
        true
    }

    fn sync_custom(&self, window: &Window) -> bool {
        let width = self.preset_width(window);
        if !self.custom_needs_sync(width) {
            return false;
        }
        if self.custom.view.try_borrow().is_ok_and(|view| {
            view.as_ref().is_some_and(|view| {
                view.buttons
                    .iter()
                    .any(|(_, button)| button.has_focus() != 0)
            })
        }) {
            let _ = self.focus_inert_status();
        }
        let retired = self.retire_custom();
        self.custom.invalidated.set(false);
        let created = self.custom_eligible(self.preset_width(window))
            && self.mount_custom(window, None).is_some();
        retired || created
    }

    fn mount_custom(&self, window: &Window, minutes: Option<CustomMinutes>) -> Option<()> {
        if self.custom.syncing.replace(true) {
            return None;
        }
        let _projecting = CustomProjection(&self.custom.syncing);
        let receipt = self.model.try_borrow().ok()?.view().receipt;
        let stamp = CustomStamp {
            serial: self.custom.serial.get().checked_add(1)?,
            presentation: self.presentation.get(),
            receipt,
        };
        self.custom.serial.set(stamp.serial);
        let row = panel_create(None)?;
        row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut buttons = Vec::new();
        if let Some(minutes) = minutes {
            for (action, id, caption, spoken, width) in [
                (
                    CustomAction::Less,
                    CUSTOM_LESS,
                    "Less".to_owned(),
                    if minutes.step(false).is_some() {
                        "Subtract five minutes from the custom duration".to_owned()
                    } else {
                        "Minimum five minutes reached. No change.".to_owned()
                    },
                    60,
                ),
                (
                    CustomAction::More,
                    CUSTOM_MORE,
                    "More".to_owned(),
                    if minutes.step(true).is_some() {
                        "Add five minutes to the custom duration".to_owned()
                    } else {
                        "Maximum ninety minutes reached. No change.".to_owned()
                    },
                    60,
                ),
                (
                    CustomAction::Start,
                    CUSTOM_START,
                    format!("Start {} min", minutes.minutes()),
                    format!("Start the selected {}-minute countdown", minutes.minutes()),
                    132,
                ),
                (
                    CustomAction::Cancel,
                    CUSTOM_CANCEL,
                    "Cancel".to_owned(),
                    "Discard custom duration without starting".to_owned(),
                    70,
                ),
            ] {
                let button =
                    custom_button(self.owner, stamp, action, id, &caption, &spoken, width)?;
                self.appearance.apply_tab(&button, false);
                row.add_child_view(Some(&mut View::from(&button)));
                buttons.push((action, button));
            }
        } else {
            let button = custom_button(
                self.owner,
                stamp,
                CustomAction::Open,
                CUSTOM_OPEN,
                "Custom timer",
                "Choose a one-shot custom countdown",
                112,
            )?;
            self.appearance.apply_tab(&button, false);
            row.add_child_view(Some(&mut View::from(&button)));
            buttons.push((CustomAction::Open, button));
        }
        if self.custom.invalidated.get()
            || self.presentation.get() != stamp.presentation
            || !self.registered(window)
            || !self.custom_eligible(self.preset_width(window))
            || self.model.try_borrow().ok()?.view().receipt != stamp.receipt
            || self.has_custom_view()
        {
            return None;
        }
        // Register the exact native objects before host layout can see them.
        self.custom.view.replace(Some(CustomView {
            stamp,
            minutes,
            row: row.clone(),
            buttons,
        }));
        self.panel.add_child_view(Some(&mut View::from(&row)));
        Some(())
    }

    fn custom_control(
        &self,
        tabs: &Tabs,
        window: &Window,
        stamp: CustomStamp,
        action: CustomAction,
    ) -> Option<(LabelButton, Option<CustomMinutes>)> {
        if self.custom.invalidated.get()
            || self.custom.syncing.get()
            || self.presentation.get() != stamp.presentation
            || self.shown.get() != Some(stamp.receipt)
            || window.is_active() == 0
            || !self.can_update(tabs, window)
            || !self.custom_eligible(self.preset_width(window))
            || self.model.try_borrow().ok()?.view().receipt != stamp.receipt
        {
            return None;
        }
        let current = self.custom.view.try_borrow().ok()?;
        let current = current.as_ref().filter(|view| view.stamp == stamp)?;
        let (_, button) = current.buttons.iter().find(|(found, _)| *found == action)?;
        if !current
            .row
            .parent_view()
            .is_some_and(|parent| same(&parent, &View::from(&self.panel)))
            || !button
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(&current.row)))
            || !exact_control(window, button, &View::from(button).as_button()?)
        {
            return None;
        }
        Some((button.clone(), current.minutes))
    }

    fn commit_custom(
        &self,
        tabs: &Tabs,
        window: &Window,
        stamp: CustomStamp,
        action: CustomAction,
    ) {
        let Some((button, minutes)) = self.custom_control(tabs, window, stamp, action) else {
            return;
        };
        let focused = button.has_focus() != 0;
        let adjusting = matches!(action, CustomAction::More | CustomAction::Less);
        if adjusting
            && minutes
                .and_then(|minutes| minutes.step(action == CustomAction::More))
                .is_none()
        {
            // Keep the same native focus at a bound. Nothing is reprojected
            // and advancing to Start still takes a separate Tab and press.
            return;
        }
        if focused && !self.focus_inert_status() {
            return;
        }
        if self.custom_control(tabs, window, stamp, action).is_none() {
            return;
        }
        let next = match (action, minutes) {
            (CustomAction::Open, None) => Some(CustomMinutes::DEFAULT),
            (CustomAction::More | CustomAction::Less, Some(minutes)) => {
                let Some(next) = minutes.step(action == CustomAction::More) else {
                    return;
                };
                Some(next)
            }
            (CustomAction::Start, Some(minutes)) => {
                if self
                    .model
                    .borrow_mut()
                    .start_custom(stamp.receipt, self.origin.elapsed(), minutes)
                    .is_err()
                {
                    return;
                }
                None
            }
            (CustomAction::Cancel, Some(_)) => None,
            _ => return,
        };
        self.retire_custom();
        let mut replacement = None;
        if self.can_update(tabs, window)
            && self.custom_eligible(self.preset_width(window))
            && self.mount_custom(window, next).is_some()
        {
            replacement = self.custom.view.borrow().as_ref().map(|view| view.stamp);
        }
        if self.can_update(tabs, window) {
            self.paint(window);
            window.layout();
            // Adjustment restores only its own role in the exact fresh draft,
            // never Start or Cancel. Open/Cancel/Start leave inert focus;
            // ordinary Tab, not a repeat of the old key, chooses a new role.
            if focused
                && adjusting
                && let Some(replacement) = replacement
                && let Some((same_action, _)) =
                    self.custom_control(tabs, window, replacement, action)
            {
                same_action.request_focus();
            }
            self.arm();
        }
    }

    fn preset_width(&self, window: &Window) -> i32 {
        window
            .client_area_bounds_in_screen()
            .width
            .min(self.panel.bounds().width)
    }

    fn preset_fits(&self, window: &Window, preset: Preset) -> bool {
        self.preset_width(window) >= preset_min_width(preset)
    }

    fn preset_visibility(&self, width: i32) -> [bool; PRESETS.len()] {
        let ready = self.start.is_enabled() != 0;
        PRESETS.map(|preset| ready && width >= preset_min_width(preset))
    }

    fn optional_controls(&self, width: i32) -> impl Iterator<Item = (&LabelButton, bool)> {
        let (view, round) = {
            let model = self.model.borrow();
            (model.view(), model.round())
        };
        let restart = restart_fits(width, view.state);
        let drafting = self.custom_draft().is_some();
        self.presets
            .iter()
            .zip(self.preset_visibility(width))
            .chain(std::iter::once((&self.restart, restart)))
            .chain(self.rounds.iter().zip(ROUND_ACTIONS.map(|action| {
                !drafting && round_control_available(width, view.state, round, action)
            })))
    }

    fn sync_optional_controls(&self, window: &Window) -> bool {
        let width = self.preset_width(window);
        if self
            .optional_controls(width)
            .all(|(control, show)| control.is_visible() == i32::from(show))
        {
            return false;
        }
        let presentation = self.presentation.get();
        let shown = self.shown.get();
        if self
            .optional_controls(width)
            .any(|(control, show)| !show && control.has_focus() != 0)
        {
            let focus_on_round = self.rounds.iter().any(|control| control.has_focus() != 0);
            let moved = self.focus_inert_status();
            if (focus_on_round && !moved)
                || self.presentation.get() != presentation
                || self.shown.get() != shown
                || !self.registered(window)
                || self.panel.is_drawn() == 0
                || window.is_active() == 0
            {
                return false;
            }
        }
        for (control, show) in self.optional_controls(width) {
            if control.is_visible() == i32::from(show) {
                continue;
            }
            if show {
                self.appearance.apply_tab(control, false);
            }
            control.set_enabled(i32::from(show));
            control.set_visible(i32::from(show));
        }
        true
    }

    fn queue_optional_layout(&self, width: i32) {
        if width < CUSTOM_CLIENT_MIN && self.has_custom_view() {
            // Record the cutoff even if a second resize arrives before
            // the deferred update, so an old held click cannot revive.
            self.custom.invalidated.set(true);
        }
        if self.panel.is_visible() == 0
            || (!self.custom_needs_sync(width)
                && self
                    .optional_controls(width)
                    .all(|(control, show)| control.is_visible() == i32::from(show)))
        {
            return;
        }
        let presentation = self.presentation.get();
        if self.optional_layout_queued.replace(Some(presentation)) == Some(presentation) {
            return;
        }
        let mut task = OptionalLayout::new(self.owner, presentation);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.optional_layout_queued.set(None);
        }
    }

    fn finish_optional_layout(&self, tabs: &Tabs, presentation: u64) {
        if self.optional_layout_queued.get() != Some(presentation) {
            return;
        }
        self.optional_layout_queued.set(None);
        if let Some(window) = self.panel.window()
            && self.presentation.get() == presentation
            && self.can_update(tabs, &window)
        {
            if self.custom_needs_sync(self.preset_width(&window)) {
                self.paint(&window);
            } else if self.sync_optional_controls(&window) {
                window.layout();
            }
        }
    }

    fn focus_command(&self) {
        if self.start.is_enabled() != 0 {
            self.start.request_focus();
        } else {
            self.stop.request_focus();
        }
    }

    fn arm(&self) {
        let view = self.model.borrow().view();
        if !matches!(view.state, State::Running { .. }) {
            return;
        }
        let Some(pulse) = self.wake.arm(self.presentation.get(), view.receipt) else {
            return;
        };
        let mut task = TimerTick::new(self.owner, pulse);
        if post_delayed_task(ThreadId::UI, Some(&mut task), SAMPLE_MS) == 0 {
            self.wake.receive(pulse);
            let warning = CefString::from("Reopen to refresh timer");
            self.status.set_text(Some(&warning));
            self.status.set_accessible_name(Some(&warning));
        }
    }

    fn tick(&self, tabs: &Tabs, pulse: Pulse) {
        if !self.wake.receive(pulse) {
            return;
        }
        let Some(window) = self.panel.window() else {
            return;
        };
        if !self.can_update(tabs, &window) {
            return;
        }
        let state = self.model.borrow().view().receipt;
        if pulse.presentation == self.presentation.get()
            && pulse.state == state
            && !self.sample_and_paint(&window, true)
        {
            self.hide(&window);
            return;
        }
        // A stale wake only releases its slot. If the current live panel
        // still needs sampling, it may arm a fresh ticket, never a catch-up.
        if self.can_update(tabs, &window) {
            self.arm();
        }
    }
}

fn preset_min_width(preset: Preset) -> i32 {
    match preset {
        Preset::ShortBreak | Preset::DeepFocus => PRESET_CLIENT_MIN,
        Preset::Focus15 => ALL_PRESETS_CLIENT_MIN,
    }
}

fn restart_fits(width: i32, state: State) -> bool {
    width >= PRESET_CLIENT_MIN && matches!(state, State::Paused { .. })
}

fn same_running_sample(observation: Observation, shown: Option<Receipt>, view: TimerView) -> bool {
    observation == Observation::Sampled
        && shown == Some(view.receipt)
        && matches!(view.state, State::Running { .. })
}

fn caption(state: State, active_layout: bool) -> String {
    match state {
        State::Ready => "Focus timer: 25:00 ready".into(),
        State::Running { remaining_seconds } => clock_caption(remaining_seconds, "left"),
        State::Paused { remaining_seconds } => clock_caption(remaining_seconds, "paused"),
        State::Finished if active_layout => "Finished".into(),
        State::Finished => "Focus timer: Finished".into(),
    }
}

fn round_caption(state: State, round: Round) -> String {
    let (name, clock) = match round.phase {
        RoundPhase::Focus => ("Focus", "focus"),
        RoundPhase::Break => ("Break", "break"),
    };
    match state {
        State::Running { remaining_seconds } | State::Paused { remaining_seconds } => {
            clock_caption(remaining_seconds, clock)
        }
        State::Finished => match round.ended {
            Some(RoundEnd::Elapsed) => format!("{name} finished"),
            Some(RoundEnd::Early) => format!("{name} ended early"),
            None => "Round unavailable".to_owned(),
        },
        State::Ready => "Focus timer: 25:00 ready".to_owned(),
    }
}

fn round_action(width: i32, state: State, round: Option<Round>) -> Option<RoundAction> {
    if width < ROUNDS_CLIENT_MIN {
        return None;
    }
    match (state, round) {
        (State::Ready | State::Finished, None) => Some(RoundAction::Start),
        (State::Running { .. } | State::Paused { .. }, Some(Round { ended: None, .. })) => {
            Some(RoundAction::End)
        }
        (
            State::Finished,
            Some(Round {
                phase,
                ended: Some(_),
                ..
            }),
        ) => Some(match phase {
            RoundPhase::Focus => RoundAction::Break,
            RoundPhase::Break => RoundAction::Focus,
        }),
        _ => None,
    }
}

fn round_control_available(
    width: i32,
    state: State,
    round: Option<Round>,
    action: RoundAction,
) -> bool {
    let standard = round_action(width, state, round);
    match action {
        RoundAction::StartShort => {
            width >= SHORT_ROUNDS_CLIENT_MIN && standard == Some(RoundAction::Start)
        }
        _ => standard == Some(action),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RoundAction {
    Start,
    End,
    Break,
    Focus,
    StartShort,
}

const ROUND_ACTIONS: [RoundAction; 5] = [
    RoundAction::Start,
    RoundAction::End,
    RoundAction::Break,
    RoundAction::Focus,
    RoundAction::StartShort,
];

impl RoundAction {
    fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::End => 1,
            Self::Break => 2,
            Self::Focus => 3,
            Self::StartShort => 4,
        }
    }
}

fn round_control(
    tabs: &Weak<Tabs>,
    action: RoundAction,
    id: i32,
    caption: &str,
    name: &str,
) -> Option<LabelButton> {
    let width = if action == RoundAction::StartShort {
        SHORT_ROUND_WIDTH
    } else {
        ROUND_WIDTH
    };
    control(tabs, Action::Round(action), id, caption, name, width)
}

fn clock_caption(seconds: u64, state: &str) -> String {
    format!("{:02}:{:02} {state}", seconds / 60, seconds % 60)
}

fn present_progress_action(
    button: &LabelButton,
    action: &str,
    available: bool,
    inactive_label: &str,
    inactive: u32,
) {
    // Do not set native disabled: that can move focus to the opposite action
    // while its predecessor is held. An unavailable button is a fixed no-op.
    let name = if available {
        format!("{action} the focus timer")
    } else {
        button.set_enabled_text_colors(inactive);
        format!("{action} unavailable in the current timer state")
    };
    let label = CefString::from(if available { action } else { inactive_label });
    button.set_text(Some(&label));
    let name = CefString::from(name.as_str());
    button.set_accessible_name(Some(&name));
    button.set_tooltip_text(Some(&name));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Menu,
    Start,
    Preset(Preset),
    Pause,
    Resume,
    Restart,
    Round(RoundAction),
    Stop,
    Done,
}

pub(super) fn menu_button(tabs: &Weak<Tabs>) -> Option<LabelButton> {
    control(
        tabs,
        Action::Menu,
        MENU_BUTTON,
        "Focus timer",
        "Open the focus timer",
        MENU_WIDTH,
    )
}

pub(super) fn exact_control(window: &Window, expected: &LabelButton, button: &Button) -> bool {
    let button_view = View::from(button);
    button.is_valid() != 0
        && button.is_drawn() != 0
        && button.is_enabled() != 0
        && same(&button_view, &View::from(expected))
        && window
            .view_for_id(expected.id())
            .is_some_and(|registered| same(&registered, &button_view))
}

fn same(a: &View, b: &View) -> bool {
    a.is_same(Some(&mut b.clone())) != 0
}

fn control(
    tabs: &Weak<Tabs>,
    action: Action,
    id: i32,
    title: &str,
    accessible: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = TimerButton::new(tabs.clone(), action, width);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(title)))?;
    let name = CefString::from(accessible);
    button.set_id(id);
    button.set_focusable(1);
    button.set_accessible_name(Some(&name));
    if action != Action::Stop {
        button.set_tooltip_text(Some(&name));
    }
    Some(button)
}

wrap_panel_delegate! {
    struct FocusTheme {
        dirty: Rc<Cell<bool>>,
        owner: WindowId,
    }

    impl ViewDelegate {
        fn on_layout_changed(&self, view: Option<&mut View>, bounds: Option<&Rect>) {
            if let (Some(view), Some(bounds), Some(tabs)) = (view, bounds, owned_tabs(self.owner))
                && let Some(timer) = tabs.focus_timer_panel()
                && same(view, &View::from(&timer.panel))
            {
                // Do not mutate the view hierarchy or focus inside layout.
                timer.queue_optional_layout(bounds.width);
            }
        }

        fn on_theme_changed(&self, _view: Option<&mut View>) {
            // CEF can reset customized colors when applying the window
            // theme. Leave the full repaint to the owned sample/show path.
            self.dirty.set(true);
        }
    }
    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct TimerStatus {
        width: Rc<Cell<i32>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width.get(), height: ROW_HEIGHT }
        }

        fn on_blur(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_focusable(0);
                view.set_enabled(0);
            }
        }
    }
    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct TimerButton {
        tabs: Weak<Tabs>,
        action: Action,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(button) = button else { return };
            let (Some(tabs), Some(window)) = (self.tabs.upgrade(), button.window()) else {
                return;
            };
            if self.action == Action::Menu {
                tabs.open_focus_timer(&window, button);
            } else if let Some(timer) = tabs.focus_timer_panel()
                && timer.invoke(&tabs, &window, button, self.action)
            {
                tabs.focus_timer_done(&window);
            }
        }
    }
}

fn custom_button(
    owner: WindowId,
    stamp: CustomStamp,
    action: CustomAction,
    id: i32,
    caption: &str,
    accessible: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = CustomButton::new(owner, stamp, action, width);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(caption)))?;
    let name = CefString::from(accessible);
    button.set_id(id);
    button.set_focusable(1);
    button.set_accessible_name(Some(&name));
    button.set_tooltip_text(Some(&name));
    Some(button)
}

wrap_button_delegate! {
    struct CustomButton {
        owner: WindowId,
        stamp: CustomStamp,
        action: CustomAction,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (owned_tabs(self.owner), button) else { return };
            let Some(window) = button.window() else { return };
            let Some(timer) = tabs.focus_timer_panel() else { return };
            let Some((expected, _)) = timer.custom_control(&tabs, &window, self.stamp, self.action)
            else { return };
            if exact_control(&window, &expected, button) {
                // Do not detach or restyle the pressed view inside CEF dispatch.
                let mut task = CommitCustom::new(self.owner, self.stamp, self.action);
                let _ = post_task(ThreadId::UI, Some(&mut task));
            }
        }
    }
}

wrap_task! {
    struct CommitCustom {
        owner: WindowId,
        stamp: CustomStamp,
        action: CustomAction,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = owned_tabs(self.owner)
                && let Some(timer) = tabs.focus_timer_panel()
                && let Some(window) = timer.panel.window()
            {
                timer.commit_custom(&tabs, &window, self.stamp, self.action);
            }
        }
    }
}

wrap_task! {
    struct OptionalLayout {
        owner: WindowId,
        presentation: u64,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = owned_tabs(self.owner)
                && let Some(timer) = tabs.focus_timer_panel()
            {
                timer.finish_optional_layout(&tabs, self.presentation);
            }
        }
    }
}

wrap_task! {
    struct TimerTick {
        owner: WindowId,
        pulse: Pulse,
    }

    impl Task {
        fn execute(&self) {
            // The queued payload is only two Copy values. A CEF task dropped
            // without executing cannot destroy a Rust Rc or native view.
            if let Some(tabs) = owned_tabs(self.owner)
                && let Some(timer) = tabs.focus_timer_panel()
            {
                timer.tick(&tabs, self.pulse);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;

    use super::*;

    #[test]
    fn wide_entry_threshold_and_countdown_label_are_exact() {
        for width in [320, 419, 431] {
            assert!(!fits_width(width));
        }
        for width in [432, 455, 456, 560] {
            assert!(fits_width(width));
        }
        assert_eq!(caption(State::Ready, false), "Focus timer: 25:00 ready");
        assert_eq!(STATUS_WIDTH + 6 + 65, ACTIVE_STATUS_WIDTH + 6 + 65 + 6 + 65);
        assert_eq!(
            caption(
                State::Running {
                    remaining_seconds: 1499
                },
                true
            ),
            "24:59 left"
        );
        assert_eq!(
            caption(
                State::Paused {
                    remaining_seconds: 1499
                },
                true
            ),
            "24:59 paused"
        );
        assert_eq!(caption(State::Finished, false), "Focus timer: Finished");
    }

    #[test]
    fn short_ready_control_preserves_standard_fit_and_is_not_a_running_action() {
        let width = SHORT_ROUNDS_CLIENT_MIN;
        assert!(!round_control_available(
            width - 1,
            State::Ready,
            None,
            RoundAction::StartShort,
        ));
        assert!(round_control_available(
            width - 1,
            State::Ready,
            None,
            RoundAction::Start,
        ));
        assert!(round_control_available(
            width,
            State::Ready,
            None,
            RoundAction::StartShort,
        ));
        let round = Round {
            cadence: RoundCadence::Short,
            phase: RoundPhase::Break,
            ended: Some(RoundEnd::Early),
        };
        assert!(!round_control_available(
            width,
            State::Finished,
            Some(round),
            RoundAction::StartShort,
        ));
        assert!(round_control_available(
            width,
            State::Finished,
            Some(round),
            RoundAction::Focus,
        ));
    }

    #[test]
    fn round_controls_never_share_a_role_or_appear_below_their_fit() {
        let width = ROUNDS_CLIENT_MIN;
        let mut round = Round {
            cadence: RoundCadence::Standard,
            phase: RoundPhase::Focus,
            ended: None,
        };
        assert_eq!(round_action(width - 1, State::Ready, None), None);
        assert_eq!(
            round_action(width, State::Ready, None),
            Some(RoundAction::Start)
        );
        assert_eq!(
            round_action(
                width,
                State::Running {
                    remaining_seconds: 1499,
                },
                Some(round),
            ),
            Some(RoundAction::End)
        );
        round.ended = Some(RoundEnd::Elapsed);
        assert_eq!(
            round_action(width, State::Finished, Some(round)),
            Some(RoundAction::Break)
        );
        assert_eq!(round_action(width - 1, State::Finished, Some(round)), None);
        round.phase = RoundPhase::Break;
        round.ended = Some(RoundEnd::Early);
        assert_eq!(
            round_action(width, State::Finished, Some(round)),
            Some(RoundAction::Focus)
        );
        assert_eq!(round_caption(State::Finished, round), "Break ended early");
    }

    #[test]
    fn compact_wide_and_all_preset_fit_boundaries_are_distinct() {
        let visible = |width| PRESETS.map(|preset| width >= preset_min_width(preset));
        assert_eq!(visible(432), [false, false, false]);
        assert_eq!(visible(559), [false, false, false]);
        assert_eq!(visible(560), [true, false, true]);
        assert_eq!(visible(631), [true, false, true]);
        assert_eq!(visible(632), [true, true, true]);
    }

    #[test]
    fn restart_fits_only_the_paused_wide_row() {
        let pause = State::Paused {
            remaining_seconds: 254,
        };
        assert!(!restart_fits(432, pause));
        assert!(!restart_fits(559, pause));
        assert!(restart_fits(560, pause));
        for state in [
            State::Ready,
            State::Finished,
            State::Running {
                remaining_seconds: 254,
            },
        ] {
            assert!(!restart_fits(632, state));
        }
    }

    #[test]
    fn clock_only_requires_a_sample_of_the_shown_running_receipt() {
        let second = std::time::Duration::from_secs;
        let mut timer = FocusTimer::new(NonZeroU64::MIN);
        let ready = timer.view();
        let sampled = Observation::Sampled;
        assert!(!same_running_sample(sampled, Some(ready.receipt), ready));
        timer.start(ready.receipt, second(0)).unwrap();
        let running = timer.view().receipt;
        let observation = timer.observe(running, second(1)).unwrap();
        let later = timer.view();
        assert!(same_running_sample(observation, Some(running), later));
        assert_eq!(caption(later.state, true), "24:59 left");
        let other = FocusTimer::new(NonZeroU64::new(2).unwrap());
        for shown in [None, Some(ready.receipt), Some(other.view().receipt)] {
            assert!(!same_running_sample(observation, shown, later));
        }
        assert!(!same_running_sample(
            Observation::Expired,
            Some(running),
            later
        ));

        timer.pause(running, second(2)).unwrap();
        let paused = timer.view();
        assert!(!same_running_sample(sampled, Some(paused.receipt), paused));
        timer.resume(paused.receipt, second(3)).unwrap();
        let resumed = timer.view();
        // Same mode re-entered by a transition, but the visible action is old.
        assert!(!same_running_sample(sampled, Some(running), resumed));
        let expiry = timer.observe(resumed.receipt, second(1501)).unwrap();
        let finished = timer.view();
        assert_eq!(expiry, Observation::Expired);
        for shown in [resumed.receipt, finished.receipt] {
            assert!(!same_running_sample(expiry, Some(shown), finished));
        }
    }

    #[test]
    fn queued_payload_is_send_and_stale_wake_cannot_clear_later_wake() {
        fn send_only<T: Send>() {}
        send_only::<(WindowId, Pulse)>();
        let timer = FocusTimer::new(NonZeroU64::MIN);
        let state = timer.view().receipt;
        let queue = WakeQueue::default();
        let old = queue.arm(1, state).unwrap();
        assert!(queue.arm(2, state).is_none());
        assert!(queue.receive(old));
        let new = queue.arm(2, state).unwrap();
        assert!(!queue.receive(old));
        assert!(queue.receive(new));
        assert!(queue.pending.get().is_none());
    }
}
