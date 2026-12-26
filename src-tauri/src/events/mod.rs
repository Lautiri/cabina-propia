//! Events (the unit of work for a party or shoot), sessions and statistics.
//!
//! * [`model`]: event types, validation and the pure effective-settings merge.
//! * [`limits`]: per-event limits (prints, sessions, hard stop) with stable error codes.
//! * [`service`]: lifecycle (draft/active/closed), sessions and CSV export on top of SQLite.
//! * [`stats`]: SQL-aggregated statistics, per event or global.
//! * [`csv`]: Excel-friendly CSV writing.
//! * [`theme`]: per-event guest screen colors with contrast validation.
//! * [`theme_extract`]: those colors derived from the assigned design.

pub mod csv;
pub mod limits;
pub mod model;
pub mod service;
pub mod stats;
pub mod theme;
pub mod theme_extract;
