//! Dedicated synthetic executable: two ordinary HostWindows, no product command.

use std::{
    cell::{Cell, RefCell},
    env, io,
    rc::Rc,
};

use cef::*;

use super::{CloseFailedFirstWindow, HostWindow, Tabs, WindowOwner, window_lifetime::WindowId};

const PORT: &str = "SYMUL_TEST_MULTIWINDOW_PORT";
const FIRST_CLOSE: &str = "SYMUL_TEST_MULTIWINDOW_FIRST_CLOSE";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    Primary,
    Secondary,
}

impl Role {
    fn index(self) -> usize {
        match self {
            Self::Primary => 0,
            Self::Secondary => 1,
        }
    }

    fn start_path(self) -> &'static str {
        match self {
            Self::Primary => "/symul-multiwindow-primary",
            Self::Secondary => "/symul-multiwindow-secondary",
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    owner: Option<WindowId>,
    browser: Option<i32>,
    installed: bool,
    closed: bool,
    destroyed: bool,
}

impl Slot {
    fn drained(self) -> bool {
        self.installed && self.closed && self.destroyed
    }
}

#[derive(Clone, Copy)]
struct Witness {
    port: u16,
    first: Role,
    slots: [Slot; 2],
    failed: bool,
}

impl Witness {
    fn index(self, owner: WindowId) -> Option<usize> {
        self.slots.iter().position(|slot| slot.owner == Some(owner))
    }

    fn first_drained(self) -> bool {
        self.slots[self.first.index()].drained()
    }

    fn ready(self) -> bool {
        self.slots
            .iter()
            .all(|slot| slot.installed && !slot.closed && !slot.destroyed)
    }

    fn verified(self) -> bool {
        !self.failed && self.slots.into_iter().all(Slot::drained)
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Off,
    Dispatching,
    Running(Witness),
}

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Off) };
    // Just like SymulApp retains the primary Tabs, retain the secondary Tabs
    // through CEF shutdown. A window-destroyed callback may precede a browser
    // close; the client then still needs to upgrade its weak Tabs reference.
    static SECONDARY_TABS: RefCell<Option<Rc<Tabs>>> = const { RefCell::new(None) };
}

pub(crate) enum Exit {
    Helper(i32),
    Verified,
    Failed,
}

pub(crate) fn run(start: impl FnOnce() -> Result<i32, Box<dyn std::error::Error>>) -> Exit {
    if !PHASE.with(|phase| {
        if !matches!(phase.get(), Phase::Off) {
            return false;
        }
        phase.set(Phase::Dispatching);
        true
    }) {
        return Exit::Failed;
    }

    let result = start();
    let witness = PHASE.with(|phase| phase.replace(Phase::Off));
    SECONDARY_TABS.with(|slot| drop(slot.take()));
    match (result, witness) {
        (Ok(code), Phase::Dispatching) => Exit::Helper(code),
        (Ok(0), Phase::Running(witness)) if witness.verified() => Exit::Verified,
        _ => Exit::Failed,
    }
}

fn destination(port: u16, role: Role) -> String {
    format!("http://127.0.0.1:{port}{}", role.start_path())
}

// The shared Linux entry calls this only after CEF subprocess dispatch.
pub(super) fn prepare_primary() -> io::Result<Option<String>> {
    if !PHASE.with(|phase| matches!(phase.get(), Phase::Dispatching)) {
        return Ok(None);
    }

    let port = env::var(PORT)
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port > 0)
        .ok_or_else(|| io::Error::other("Missing synthetic multiwindow loopback port"))?;
    let first = match env::var(FIRST_CLOSE).as_deref() {
        Ok("primary") => Role::Primary,
        Ok("secondary") => Role::Secondary,
        _ => {
            return Err(io::Error::other(
                "Missing synthetic multiwindow close order",
            ));
        }
    };
    PHASE.with(|phase| {
        phase.set(Phase::Running(Witness {
            port,
            first,
            slots: [Slot::default(); 2],
            failed: false,
        }));
    });
    Ok(Some(destination(port, Role::Primary)))
}

fn update(f: impl FnOnce(&mut Witness) -> bool) {
    let (ready, first_drained) = PHASE.with(|phase| {
        let Phase::Running(mut witness) = phase.get() else {
            return (false, false);
        };
        let was_ready = witness.ready();
        let was_drained = witness.first_drained();
        if !f(&mut witness) {
            witness.failed = true;
        }
        phase.set(Phase::Running(witness));
        (
            !witness.failed && !was_ready && witness.ready(),
            !witness.failed && !was_drained && witness.first_drained(),
        )
    });
    if ready {
        println!("Symul multiwindow fixture: both installed");
    }
    if first_drained {
        println!("Symul multiwindow fixture: requested first owner drained");
    }
}

fn register(role: Role, owner: WindowId) {
    update(|witness| {
        if witness.index(owner).is_some() || witness.slots[role.index()].owner.is_some() {
            return false;
        }
        witness.slots[role.index()].owner = Some(owner);
        true
    });
}

// Called before window_create_top_level, after reserving the production owner.
pub(super) fn register_primary(owner: WindowId) {
    register(Role::Primary, owner);
}

// Called only after the primary window_create_top_level call returned its window.
// HostWindow remains the same constructor and delegate as in the normal browser.
pub(super) fn start_secondary(primary: &WindowOwner, primary_window: &Window) {
    let Some(port) = PHASE.with(|phase| match phase.get() {
        Phase::Running(witness)
            if !witness.failed && witness.slots[Role::Primary.index()].installed =>
        {
            Some(witness.port)
        }
        _ => None,
    }) else {
        return;
    };

    let installed = if let Some(owner) = primary.fixture_secondary() {
        let id = owner.fixture_id();
        register(Role::Secondary, id);
        let tabs = Rc::new(Tabs::default());
        tabs.bind_window_owner(Rc::clone(&owner));
        SECONDARY_TABS.with(|slot| {
            if slot.borrow().is_some() {
                super::inconsistent("the fixture already owns a secondary tab set");
            }
            slot.replace(Some(Rc::clone(&tabs)));
        });
        let mut delegate =
            HostWindow::new(destination(port, Role::Secondary), Rc::clone(&owner), tabs);
        if window_create_top_level(Some(&mut delegate)).is_none() {
            owner.create_aborted();
        }
        PHASE.with(|phase| match phase.get() {
            Phase::Running(witness) => {
                !witness.failed && witness.slots[Role::Secondary.index()].installed
            }
            _ => false,
        })
    } else {
        false
    };
    if !installed {
        update(|_| false);
        // An already installed primary must drain normally even if this
        // fixture failed to install its secondary. Never quit CEF directly.
        let mut cleanup = CloseFailedFirstWindow::new(primary_window.clone());
        if post_task(ThreadId::UI, Some(&mut cleanup)) == 0 {
            super::inconsistent("could not schedule fixture window cleanup");
        }
    }
}

pub(super) fn browser_bound(owner: WindowId, browser: i32) {
    update(|witness| {
        let Some(index) = witness.index(owner) else {
            return false;
        };
        if browser <= 0
            || witness
                .slots
                .iter()
                .any(|slot| slot.browser == Some(browser))
        {
            return false;
        }
        let slot = &mut witness.slots[index];
        if slot.browser.is_some() || slot.installed || slot.closed || slot.destroyed {
            return false;
        }
        slot.browser = Some(browser);
        true
    });
}

pub(super) fn window_installed(owner: WindowId) {
    update(|witness| {
        let Some(index) = witness.index(owner) else {
            return false;
        };
        let slot = &mut witness.slots[index];
        if slot.browser.is_none() || slot.installed || slot.closed || slot.destroyed {
            return false;
        }
        slot.installed = true;
        true
    });
}

pub(super) fn browser_closed(owner: WindowId, browser: i32) {
    update(|witness| {
        let Some(index) = witness.index(owner) else {
            return false;
        };
        if index != witness.first.index() && !witness.first_drained() {
            return false;
        }
        let slot = &mut witness.slots[index];
        if slot.browser != Some(browser) || !slot.installed || slot.closed {
            return false;
        }
        slot.closed = true;
        true
    });
}

pub(super) fn window_destroyed(owner: WindowId) {
    update(|witness| {
        let Some(index) = witness.index(owner) else {
            return false;
        };
        if index != witness.first.index() && !witness.first_drained() {
            return false;
        }
        let slot = &mut witness.slots[index];
        if !slot.installed || slot.destroyed {
            return false;
        }
        slot.destroyed = true;
        true
    });
}

#[test]
fn helper_dispatch_is_exclusive_and_failure_resets_fixture_state() {
    let helper = run(|| {
        assert!(matches!(PHASE.with(Cell::get), Phase::Dispatching));
        assert!(matches!(
            run(|| panic!("nested fixture dispatch must not start")),
            Exit::Failed
        ));
        Ok(7)
    });
    assert!(matches!(helper, Exit::Helper(7)));
    assert!(matches!(PHASE.with(Cell::get), Phase::Off));

    let failed = run(|| Err(io::Error::other("synthetic launch failed").into()));
    assert!(matches!(failed, Exit::Failed));
    assert!(matches!(PHASE.with(Cell::get), Phase::Off));
}
