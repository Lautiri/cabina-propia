//! Photo-strip compositor: layouts, grading and rendering to print-ready JPEG.

pub mod grading;
pub mod layout;
pub mod render;
pub mod service;
pub mod template;
pub mod template_render;
pub mod template_store;
pub mod text;

pub use render::{compose, render, ComposeError, ComposeOptions, Photo, Rendered, TextItem};
