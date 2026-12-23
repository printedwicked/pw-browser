# pwb

A web browser engine written from scratch in Rust, with no dependencies.

First target: draw the printedwicked.com home page the way Chrome does. No JavaScript yet.

## Where it stands

| Stage | What it does | Status |
|---|---|---|
| 1. HTML | text to document tree (`src/html.rs`, `src/dom.rs`) | working, tested |
| 2. CSS | rules, selectors, `@media`, cascade, inheritance, layers, `var()`, `oklch()` and `color-mix()` (`src/css.rs`, `src/style.rs`) | working, tested |
| 3. Layout | block, inline, floats, flex, grid, tables, positioning (`src/layout.rs`) | working, tested |
| 4. Paint | boxes, pictures and text into a window (`src/raster.rs`, `src/win/`) | working on Windows |

Not there yet: attaching files to forms, `::before` and `::after`, words and masks inside SVG drawings, `<picture>` choices, turning things on the flat (`rotate`), video that a page feeds in through scripts. Films play in a window of their own.

`fixtures/media.html` holds 96 pictures, films and frames in every common arrangement; a test keeps their sizes the same as Chrome's (`fixtures/media.txt`).

## What the browser adds

| | |
|---|---|
| Inspect (F12) | every request, editable and re-sendable to sites on the My sites list only; hold mode; a lesson |
| Claude (F2) | side panel through the Claude Code sign-in on this computer; restyles a site, keeps, finds and opens pages. Driving in private mode needs its own tick, off again after every switch |
| Save, `shelf`, `digest` | pages read for 30 seconds or kept, searchable; a daily digest, readable aloud; full copy to PW Archive |
| Map | a site as a tree, layers up and down; drag branches into a ZIM (`src/zim.rs`, checked with libzim); videos over 90 seconds on top, with length and size, as rows or thumbnails |
| Crawl (Ctrl+K) | a spider walks the page and marks what it finds; beside it, the pages you've read and kept drawn as a brain. *Follow the site* sends it on from page to page |
| Video | a player with buttons (`src/win/player.rs`) for plain files and HLS; copies plain video files and unlocked HLS; anything copy-protected is left alone |
| Rate meter | bytes down and up a second, at the bottom of the window, in the map and in the player |
| Relief dock, `bench`, `pins` | pictures to MeshSmith for depth maps, or mocked up on the shop's live list of blanks |
| Find (Ctrl+F) | words on the page, with a count; Enter or F3 for the next, Shift for the one before, Esc to close |
| Private (Ctrl+Shift+H) | a blank new tab; its Status page has its own encrypted history, pins and watch-later queue, and says whether the archive is connected; right-click a list of videos to queue all of them; films kept in PW Archive's encrypted locker with a full encrypted copy here to play from, or only here |
| `work` | workspaces, opened in the everyday browser |
| Tabs and forms | sign-ins to the owner's own sites are kept encrypted, behind Windows Hello; other sites get no cookies |
| `pwb drive` | steers the window from a terminal while its box is ticked |

Everything it remembers is under `%APPDATA%\pwb`.

### Crawl

`src/crawl.rs` finds and walks, `src/brain.rs` draws the brain, `src/ink.rs` draws quickly, `src/win/crawl.rs` is the pane.

- **Marks** are found, not decoration: a page you already know, a way onward, a number (job, version), a word for trouble,
  and the page's own key words (used here far more than on the pages before it). No model is asked anything.
- **Brain.** Your sites in front, kept pages on top, read ones at the sides, sites in the middle, this crawl where the eyes
  are, pages seen but not walked in the cerebellum. Pages that share enough telling words are tied. A dashed tie is one the
  spider found: this page names that one.
- **Follow the site** is off until pressed. It opens pages in the tab in front, one at a time, at most 40 a press; stays on
  the site and stops if a page leads off it; reads robots.txt first (not on your own sites); and never opens an address
  that looks like it does something (log out, delete, cart, admin).
- Nothing it walks is saved: closing the pane forgets it. Private mode never looks at the shelf.
- With animations off in Windows, marks appear at once and nothing moves.
- `cargo run --release --example spider -- <folder>` pictures both without a window.

## Use

    cargo test
    cargo run --release -- tree  fixtures/printedwicked-home/home.html
    cargo run --release -- stats fixtures/printedwicked-home/home.html fixtures/printedwicked-home/home.css
    cargo run --release -- style fixtures/printedwicked-home/home.html h1 fixtures/printedwicked-home/home.css
