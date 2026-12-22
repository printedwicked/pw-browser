# pwb

A web browser engine written from scratch in Rust, with no dependencies.

First target: draw the printedwicked.com home page the way Chrome does. No JavaScript yet.

## Where it stands

| Stage | What it does | Status |
|---|---|---|
| 1. HTML | text to document tree (`src/html.rs`, `src/dom.rs`) | working, tested |
| 2. CSS | rules, selectors, `@media`, cascade, inheritance, `var()` (`src/css.rs`, `src/style.rs`) | working, tested |
| 3. Layout | every box gets a size and a position | not started |
| 4. Paint | boxes and text into a picture, compared with Chrome | not started |

On the saved home page (`fixtures/printedwicked-home`): 371 elements, 400 style rules after media queries,
parsed and styled in about 20 ms.

Known gaps found on that page, to close in stage 3: `clamp()`, `calc()`, `vw`/`vh` and `%` lengths are kept as
text, not resolved; `:hover`, `:not()`, `::before` and attribute operators other than `=` never match;
`flex` and `grid` are recognised but not laid out.

## Use

    cargo test
    cargo run --release -- tree  fixtures/printedwicked-home/home.html
    cargo run --release -- stats fixtures/printedwicked-home/home.html fixtures/printedwicked-home/home.css
    cargo run --release -- style fixtures/printedwicked-home/home.html h1 fixtures/printedwicked-home/home.css
