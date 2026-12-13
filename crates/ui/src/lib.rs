//! Openbar5000's windows, written in Slint (`ui/*.slint`, compiled by the
//! build script), and a few helpers for what they show.

slint::include_modules!();

mod model;

pub use model::{cover_image_from_rgba, format_duration, placeholder_cover_image};
