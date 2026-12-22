//! pwb: a web browser engine written from scratch, with no dependencies.
//!
//! Pipeline: HTML text -> [`html`] -> [`dom`] tree -> [`css`] + [`style`] -> computed styles
//! -> layout -> paint. Stages 1 and 2 exist; layout and paint are next.

pub mod color;
pub mod css;
pub mod dom;
pub mod html;
pub mod style;
