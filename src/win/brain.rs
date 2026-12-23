//! Claude, through the Claude Code program on this computer and the owner's own sign-in. No key is kept here, and it is
//! started with every tool off: it can only answer.

use super::ffi::wide;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const NOT_SET_UP: &str = "Claude isn't set up on this computer yet. Press \"Set up Claude\" below: it installs Claude Code and asks you to sign in, once.";

fn program() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("USERPROFILE")?);
    let mut places = vec![home.join(".local\\bin\\claude.exe")];
    if let Some(p) = std::env::var_os("PATH") {
        places.extend(std::env::split_paths(&p).map(|d| d.join("claude.exe")));
    }
    places.into_iter().find(|p| p.is_absolute() && p.is_file())
}

pub fn ready() -> bool {
    program().is_some()
}

/// One question, one answer. Takes a while: call it off the window's thread.
pub fn ask(role: &str, input: &str) -> Result<String, String> {
    let program = program().ok_or(NOT_SET_UP)?;
    let mut child = Command::new(program)
        .args(["-p", "--model", "opus", "--effort", "medium", "--tools", "", "--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence", "--output-format", "text", "--system-prompt", role])
        // The plan he signs in with, never a metered key left in the environment.
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // No console window.
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("Couldn't start Claude: {e}"))?;
    let (mut stdin, input) = (child.stdin.take(), input.to_string());
    std::thread::spawn(move || {
        if let Some(s) = &mut stdin {
            let _ = s.write_all(input.as_bytes());
        }
    });
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).trim().to_string()
        })
    };
    let out = read(child.stdout.take().map(|r| Box::new(r) as _));
    let err = read(child.stderr.take().map(|r| Box::new(r) as _));
    let clock = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if clock.elapsed() < Duration::from_secs(240) => std::thread::sleep(Duration::from_millis(80)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Claude took too long, so I stopped waiting.".into());
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let low = format!("{out} {err}").to_lowercase();
    if !status.success() {
        if ["/login", "not logged in", "log in", "auth login", "authentication"].iter().any(|w| low.contains(w)) {
            return Err("Claude needs you to sign in. Press \"Set up Claude\" below.".into());
        }
        return Err(format!("Claude couldn't answer: {}", crate::memory::cut(if out.is_empty() { &err } else { &out }, 300)));
    }
    if out.is_empty() {
        return Err("Claude sent back an empty answer.".into());
    }
    Ok(out)
}

/// Open a terminal that installs Claude Code with its official installer, if it's missing, and signs in. Only ever run by
/// the person pressing the button.
pub fn set_up() -> Result<(), String> {
    let steps = "$c = \"$HOME\\.local\\bin\\claude.exe\"; $f = Get-Command claude.exe -ErrorAction SilentlyContinue; if ($f) { $c = $f.Source } elseif (!(Test-Path $c)) { irm https://claude.ai/install.ps1 | iex }; & $c auth login; Write-Host ''; Write-Host 'All set. You can close this window and go back to the browser.'";
    Command::new("powershell.exe").args(["-NoProfile", "-NoExit", "-Command", steps]).creation_flags(0x10).spawn().map(|_| ()).map_err(|e| format!("Couldn't open a terminal: {e}"))
}

/// Read text aloud into a sound file with a Windows voice, then play it.
pub fn speak(text: &str, wav: &std::path::Path) -> Result<(), String> {
    let txt = wav.with_extension("txt");
    std::fs::write(&txt, format!("\u{feff}{text}")).map_err(|e| e.to_string())?;
    let q = |p: &std::path::Path| format!("'{}'", p.display().to_string().replace('\'', "''"));
    let steps = format!("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile({}); $s.Speak([IO.File]::ReadAllText({})); $s.Dispose()", q(wav), q(&txt));
    let r = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &steps]).creation_flags(0x0800_0000).output();
    let _ = std::fs::remove_file(&txt);
    match r {
        Ok(o) if o.status.success() && wav.is_file() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("The Windows voice didn't work.").to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Open a file with whatever normally opens it.
pub fn play(file: &std::path::Path) {
    unsafe { super::ffi::ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(&file.display().to_string()).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
}
