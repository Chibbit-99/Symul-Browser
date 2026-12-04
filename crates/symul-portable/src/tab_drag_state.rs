//! A tab drag's preview lifecycle. No capture or native window actions.

pub type TabId = u64;

/// A caller-owned preview handle, not pixels or a screenshot URL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreviewId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureRequest {
    tab: TabId,
    generation: u64,
}

impl CaptureRequest {
    pub fn tab(self) -> TabId {
        self.tab
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaintRequest {
    capture: CaptureRequest,
    preview: PreviewId,
}

impl PaintRequest {
    pub fn preview(self) -> PreviewId {
        self.preview
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DragStarted {
    pub capture: Option<CaptureRequest>,
    /// If replacing a drag that already hid the page, restore it first.
    pub restore_page: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Tracking,
    Capturing(CaptureRequest),
    Painting(PaintRequest),
    Hidden(PreviewId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Drag {
    tab: TabId,
    phase: Phase,
}

#[derive(Debug, Default)]
pub struct TabDragState {
    generation: u64,
    drag: Option<Drag>,
}

impl TabDragState {
    /// Request a split preview only for an inactive tab in an unsplit window
    /// that contains at least two tabs.
    pub fn start(
        &mut self,
        tab: TabId,
        active_tab: Option<TabId>,
        has_split: bool,
        tab_count: usize,
    ) -> DragStarted {
        let restore_page = self.end();
        let capture = if active_tab != Some(tab) && !has_split && tab_count >= 2 {
            self.generation.checked_add(1).map(|generation| {
                self.generation = generation;
                CaptureRequest { tab, generation }
            })
        } else {
            None
        };
        self.drag = Some(Drag {
            tab,
            phase: capture.map_or(Phase::Tracking, Phase::Capturing),
        });
        DragStarted {
            capture,
            restore_page,
        }
    }

    pub fn dragged_tab(&self) -> Option<TabId> {
        self.drag.as_ref().map(|drag| drag.tab)
    }

    pub fn preview(&self) -> Option<PreviewId> {
        match self.drag.as_ref()?.phase {
            Phase::Painting(request) => Some(request.preview),
            Phase::Hidden(preview) => Some(preview),
            _ => None,
        }
    }

    /// Accept a capture only from the current request. Starting another drag
    /// of the same tab does not allow the previous capture to be reused.
    pub fn captured(
        &mut self,
        request: CaptureRequest,
        preview: Option<PreviewId>,
    ) -> Option<PaintRequest> {
        let drag = self.drag.as_mut()?;
        if drag.phase != Phase::Capturing(request) {
            return None;
        }
        let paint = preview.map(|preview| PaintRequest {
            capture: request,
            preview,
        });
        drag.phase = paint.map_or(Phase::Tracking, Phase::Painting);
        paint
    }

    /// Acknowledge the preview has painted. True permits the caller to hide
    /// the native page now, never before or for a stale paint request.
    pub fn painted(&mut self, request: PaintRequest) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if drag.phase != Phase::Painting(request) {
            return false;
        }
        drag.phase = Phase::Hidden(request.preview);
        true
    }

    /// Clear a drag. True means the caller must restore a page that was hidden.
    pub fn end(&mut self) -> bool {
        self.drag
            .take()
            .is_some_and(|drag| matches!(drag.phase, Phase::Hidden(_)))
    }
}
