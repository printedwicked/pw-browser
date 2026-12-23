# pwb

A web browser engine written from scratch in Rust, with no dependencies.

First target: draw the printedwicked.com home page the way Chrome does. No JavaScript yet.

## Where it stands

| Stage | What it does | Status |
|---|---|---|
| 1. HTML | text to document tree (`src/html.rs`, `src/dom.rs`) | working, tested |
| 2. CSS | rules, selectors, `@media`, cascade, inheritance, `var()` (`src/css.rs`, `src/style.rs`) | working, tested |
| 3. Layout | block, inline, floats, flex, grid, tables, positioning (`src/layout.rs`) | working, tested |
| 4. Paint | boxes, pictures and text into a window (`src/raster.rs`, `src/win/`) | working on Windows |

Not there yet: JavaScript, attaching files to forms, SVG pictures, web fonts, playing video in the page.

## What the browser adds

| | |
|---|---|
| Inspect (F12) | every request, editable and re-sendable to sites on the My sites list only; hold mode; a lesson |
| Claude (F2) | side panel through the Claude Code sign-in on this computer; restyles a site, keeps, finds and opens pages |
| Save, `shelf`, `digest` | pages read for 30 seconds or kept, searchable; a daily digest, readable aloud; full copy to PW Archive |
| Map | a site as a tree, layers up and down; drag branches into a ZIM (`src/zim.rs`, checked with libzim) |
| Video | copies plain video files and unlocked HLS; anything copy-protected is left alone |
| Relief dock, `bench`, `pins` | pictures to MeshSmith for depth maps, or mocked up on the shop's live list of blanks |
| Private (Ctrl+Shift+H) | its own encrypted history, pins and watch-later queue |
| `work` | workspaces, opened in the everyday browser |
| Tabs and forms | sign-ins to the owner's own sites are kept encrypted, behind Windows Hello; other sites get no cookies |
| `pwb drive` | steers the window from a terminal while its box is ticked |

Everything it remembers is under `%APPDATA%\pwb`.

## Use

    cargo test
    cargo run --release -- tree  fixtures/printedwicked-home/home.html
    cargo run --release -- stats fixtures/printedwicked-home/home.html fixtures/printedwicked-home/home.css
    cargo run --release -- style fixtures/printedwicked-home/home.html h1 fixtures/printedwicked-home/home.css
