//! The observation layer's capture: how a reader moved through a slide, after Pathology-CoT
//! (Wang et al., arXiv:2510.04587):
//!
//! - [`log`]: the raw viewing log of a read, event for event (`CaptureEvent`, spec 0.1):
//!   views sampled at a fixed rate, attention, and what the reader did.
//! - [`steps`]: the log made into typed steps (orient, look, sweep, peek) with the
//!   Pathology-CoT thresholds, and a summary (time by view band, how much was read at 10x).
//!
//! Positions are level-0 pixels; times are milliseconds since the read began, on a monotonic
//! clock. Nothing here holds or sends pixels.

pub mod log;
pub mod steps;

pub use log::{Event, Log, Recorder, SessionInfo, Viewport};
pub use steps::{Band, Frame, Step, StepKind, Summary};
