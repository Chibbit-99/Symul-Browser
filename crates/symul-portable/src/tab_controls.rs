//! Revalidate inert tab controls before producing an action for the current tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabSnapshot {
    pub id: u64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_loading: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Back,
    Forward,
    Reload,
    Stop,
}

impl Control {
    fn available(self, tab: TabSnapshot) -> bool {
        match self {
            Self::Back => tab.can_go_back,
            Self::Forward => tab.can_go_forward,
            Self::Reload => !tab.is_loading,
            Self::Stop => tab.is_loading,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    Back(u64),
    Forward(u64),
    Reload(u64),
    Stop(u64),
}

pub struct TabControls {
    rendered: Option<TabSnapshot>,
}

impl TabControls {
    pub fn new(rendered: Option<TabSnapshot>) -> Self {
        Self { rendered }
    }

    pub fn is_enabled(&self, control: Control) -> bool {
        self.rendered.is_some_and(|tab| control.available(tab))
    }

    /// Both snapshots must allow the action and refer to the same live tab.
    /// The host must not reuse tab IDs while a rendered control can still fire.
    pub fn select(&self, control: Control, current: Option<TabSnapshot>) -> Option<Intent> {
        let rendered = self.rendered?;
        let current = current?;
        if rendered.id != current.id {
            return None;
        }
        if !control.available(rendered) || !control.available(current) {
            return None;
        }

        Some(match control {
            Control::Back => Intent::Back(current.id),
            Control::Forward => Intent::Forward(current.id),
            Control::Reload => Intent::Reload(current.id),
            Control::Stop => Intent::Stop(current.id),
        })
    }
}
