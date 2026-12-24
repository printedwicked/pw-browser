//! pwb: a web browser engine written from scratch, with no dependencies.
//!
//! Pipeline: HTML text -> [`html`] -> [`dom`] tree -> [`css`] + [`style`] -> computed styles
//! -> [`layout`] boxes -> [`raster`] pixels. The window, network and text drawing are in `win` (Windows only).

pub mod blank;
pub mod brain;
pub mod brotli;
pub mod inflate;
pub mod shade;
pub mod canvas;
pub mod gpu;
pub mod color;
pub mod crawl;
pub mod css;
pub mod dom;
pub mod find;
pub mod font;
pub mod form;
pub mod html;
pub mod ink;
pub mod jar;
pub mod js;
pub mod json;
pub mod layout;
pub mod length;
pub mod memory;
pub mod raster;
pub mod reader;
pub mod site;
pub mod style;
pub mod svg;
pub mod talk;
pub mod url;
pub mod zim;
pub mod web;
#[cfg(windows)]
pub mod win;
