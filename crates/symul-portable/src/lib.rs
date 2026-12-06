#![forbid(unsafe_code)]

//! Portable browser state models. This crate does not talk to the renderer.

pub mod calculator;
pub mod crash_reload;
pub mod deadline_cadence;
pub mod focus_timer;
pub mod tab_controls;
pub mod tab_drag_state;
