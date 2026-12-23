//! The browser window. `pw-browser [address]`
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    pwb::win::run(std::env::args().nth(1).as_deref(), None);
    #[cfg(not(windows))]
    eprintln!("The browser window needs Windows. The engine itself runs anywhere: see `pwb`.");
}
