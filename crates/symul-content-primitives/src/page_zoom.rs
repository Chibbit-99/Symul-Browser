//! In-memory zoom for one live tab. This module does not call the browser.
//!
//! The host owns the tab identity and must supply increasing generations for its
//! committed documents. Give a replacement tab a fresh identity. Only apply a
//! receipt to the browser bound to its document, after checking `is_current`.

use std::num::NonZeroU64;

/// The first preview's supported steps, expressed as whole percentages.
pub const ZOOM_STEPS: [u16; 9] = [67, 80, 90, 100, 110, 125, 150, 175, 200];
const DEFAULT_STEP: usize = 3;

/// Identifies one committed document in one tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ZoomDocument {
    tab: NonZeroU64,
    generation: NonZeroU64,
}

impl ZoomDocument {
    pub fn tab(self) -> NonZeroU64 {
        self.tab
    }

    pub fn generation(self) -> NonZeroU64 {
        self.generation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ZoomCommand {
    In,
    Out,
    Reset,
    SetPercent(u16),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ZoomError {
    StaleDocument,
    UnsupportedPercent,
    RevisionExhausted,
}

/// A value a host can apply to the exact current browser document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ZoomReceipt {
    document: ZoomDocument,
    revision: u64,
    percent: u16,
}

impl ZoomReceipt {
    pub fn document(self) -> ZoomDocument {
        self.document
    }

    pub fn percent(self) -> u16 {
        self.percent
    }
}

/// Keep exactly one instance per live tab. No preferences survive dropping it.
#[derive(Debug)]
pub struct TabZoom {
    tab: NonZeroU64,
    last_generation: Option<NonZeroU64>,
    document: Option<ZoomDocument>,
    step: usize,
    revision: u64,
}

impl TabZoom {
    pub fn new(tab: NonZeroU64) -> Self {
        Self {
            tab,
            last_generation: None,
            document: None,
            step: DEFAULT_STEP,
            revision: 0,
        }
    }

    /// Bind a newer document and return the zoom to apply to it. This preview
    /// retains the setting within the same live tab across navigation.
    pub fn bind(&mut self, generation: NonZeroU64) -> Result<ZoomReceipt, ZoomError> {
        if self.last_generation.is_some_and(|last| generation <= last) {
            return Err(ZoomError::StaleDocument);
        }
        let document = ZoomDocument {
            tab: self.tab,
            generation,
        };
        self.last_generation = Some(generation);
        self.document = Some(document);
        self.revision = 0;
        Ok(self.receipt(document))
    }

    /// Revoke a document when its authority ends. Obsolete callbacks are inert.
    pub fn unbind(&mut self, document: ZoomDocument) -> Result<(), ZoomError> {
        if self.document != Some(document) {
            return Err(ZoomError::StaleDocument);
        }
        self.document = None;
        Ok(())
    }

    /// A bound tab can change only its own document's zoom. Bounds and a
    /// redundant reset return no new receipt; unsupported choices are rejected.
    pub fn apply(
        &mut self,
        document: ZoomDocument,
        command: ZoomCommand,
    ) -> Result<Option<ZoomReceipt>, ZoomError> {
        if self.document != Some(document) {
            return Err(ZoomError::StaleDocument);
        }
        let step = match command {
            ZoomCommand::In => (self.step + 1).min(ZOOM_STEPS.len() - 1),
            ZoomCommand::Out => self.step.saturating_sub(1),
            ZoomCommand::Reset => DEFAULT_STEP,
            ZoomCommand::SetPercent(percent) => ZOOM_STEPS
                .binary_search(&percent)
                .map_err(|_| ZoomError::UnsupportedPercent)?,
        };
        if step == self.step {
            return Ok(None);
        }

        self.revision = self
            .revision
            .checked_add(1)
            .ok_or(ZoomError::RevisionExhausted)?;
        self.step = step;
        Ok(Some(self.receipt(document)))
    }

    /// Check just before applying a deferred effect. A later change, different
    /// tab or document, or unbind invalidates old receipts.
    pub fn is_current(&self, receipt: ZoomReceipt) -> bool {
        self.document == Some(receipt.document) && self.receipt(receipt.document) == receipt
    }

    fn receipt(&self, document: ZoomDocument) -> ZoomReceipt {
        ZoomReceipt {
            document,
            revision: self.revision,
            percent: ZOOM_STEPS[self.step],
        }
    }
}
