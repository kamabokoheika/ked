//! ked CLI: a thin, dependency-free shell around the pure core.
//! Handles argv, ~/.kedrc, file I/O (on Save events), hooks and the REPL loop.
//! All editing decisions live in `core.rs`; this file only moves bytes.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::Command;

use ked::core::{Editor, Event, HookPoint, Lang};

mod aihelp;

fn main() {
    std::process::exit(run());
}

/// Enable ANSI escape sequences on legacy Windows consoles (no-op elsewhere).
#[cfg(windows)]
fn enable_vt() {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(nstdhandle: u32) -> *mut c_void;
        fn GetConsoleMode(hconsolemodehandle: *mut c_void, lpmode: *mut u32) -> i32;
        fn SetConsoleMode(hconsolemodehandle: *mut c_void, dwmode: u32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut m: u32 = 0;
        if GetConsoleMode(h, &mut m) != 0 {
            SetConsoleMode(h, m | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
}

#[cfg(not(windows))]
fn enable_vt() {}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Load ~/.kedrc (unless KED_NO_RC is set — used by tests for determinism).
fn load_rc(ed: &mut Editor) {
    if std::env::var_os("KED_NO_RC").is_some() {
        return;
    }
    let Some(home) = home_dir() else { return };
    let Ok(s) = std::fs::read_to_string(home.join(".kedrc")) else {
        return;
    };
    for line in s.lines() {
        ed.apply_rc(line);
    }
}

fn write_buffer(ed: &Editor, path: &str) -> std::io::Result<()> {
    std::fs::write(path, ed.content())
}

/// Run a user hook through the system shell. Only called with --allow-hooks.
fn run_hook(cmd: &str) {
    let status = if cfg!(windows) {
        Command::new("cmd").args(["/C", cmd]).status()
    } else {
        Command::new("sh").args(["-c", cmd]).status()
    };
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("ked: hook exited with {s}"),
        Err(e) => eprintln!("ked: hook: {e}"),
    }
}

fn usage_error(lang: Lang, msg_ja: &str, msg_en: &str) -> i32 {
    eprintln!("ked: {}", m2e(lang, msg_ja, msg_en));
    2
}

fn m2e(lang: Lang, ja: &str, en: &str) -> String {
    match lang {
        Lang::Ja => ja.to_string(),
        Lang::En => en.to_string(),
    }
}

fn run() -> i32 {
    enable_vt();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ed = Editor::new();
    load_rc(&mut ed);

    let mut file: Option<String> = None;
    let mut allow_hooks = false;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-h" | "--help" => {
                print!("{}", aihelp::cli_help(ed.config().lang));
                return 0;
            }
            "--ai-help" => {
                print!("{}", aihelp::ai_help(ed.config().lang));
                return 0;
            }
            "-v" | "--version" => {
                print!("{}", aihelp::version_text(ed.config().lang));
                return 0;
            }
            "--color" => ed.config_mut().color = true,
            "--no-color" => ed.config_mut().color = false,
            "--strict" => ed.config_mut().strict = true,
            "--allow-hooks" => {
                allow_hooks = true;
                ed.set_hooks_allowed(true);
            }
            "--lang" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return usage_error(
                        ed.config().lang,
                        "--lang には ja または en を指定してください",
                        "--lang needs ja|en",
                    );
                };
                match Lang::parse(v) {
                    Some(l) => ed.config_mut().lang = l,
                    None => {
                        return usage_error(
                            ed.config().lang,
                            &format!("--lang には ja または en を指定してください（入力: '{v}'）"),
                            &format!("--lang needs ja|en (got '{v}')"),
                        )
                    }
                }
            }
            _ if a.starts_with('-') && a.len() > 1 => {
                return usage_error(
                    ed.config().lang,
                    &format!("不明なオプション '{a}'（'ked --help' を参照）"),
                    &format!("unknown option '{a}' (see 'ked --help')"),
                );
            }
            _ => {
                if file.is_some() {
                    return usage_error(
                        ed.config().lang,
                        "ファイルは 1 つだけ指定できます",
                        "only one file can be given",
                    );
                }
                file = Some(a.to_string());
            }
        }
        i += 1;
    }
    ed.set_hooks_allowed(allow_hooks);

    // Open the file if it exists; a missing file starts a fresh buffer.
    if let Some(f) = &file {
        match std::fs::read(f) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => ed.load_str(&text),
                Err(_) => {
                    // Never risk rewriting a file we cannot decode losslessly.
                    eprintln!(
                        "ked: {}",
                        m2e(
                            ed.config().lang,
                            &format!(
                                "{f}: UTF-8 として不正なバイト列があります。開けません（まず UTF-8 へ変換してください）"
                            ),
                            &format!(
                                "{f}: not valid UTF-8 - refusing to open (convert it to UTF-8 first)"
                            )
                        )
                    );
                    return 1;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                eprintln!("ked: {f}: {e}");
                return 1;
            }
        }
        ed.set_path(Some(f.clone()));
    }

    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal();
    let mut reader = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    if interactive {
        let _ = writeln!(out, "{}", aihelp::banner(ed.config().lang));
        let _ = out.flush();
    }

    let mut line = String::new();
    let mut io_failed = false;
    loop {
        if interactive {
            let prompt = if ed.in_heredoc() { "...> " } else { "ked> " };
            let _ = write!(out, "{prompt}");
            let _ = out.flush();
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                // stdin closed without an explicit quit: warn only.
                if ed.is_dirty() {
                    eprintln!(
                        "ked: {}",
                        m2e(
                            ed.config().lang,
                            "未保存の変更があります（保存するには 'sq'）",
                            "unsaved changes (use 'sq' to save)"
                        )
                    );
                }
                break;
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("ked: {e}");
                io_failed = true;
                break;
            }
        }

        let output = ed.execute(&line);
        if !output.is_empty() {
            let _ = writeln!(out, "{output}");
            let _ = out.flush();
        }

        // React to core events: the host does the I/O, never the core.
        for ev in ed.take_events() {
            match ev {
                Event::Saved => {
                    if let Some(f) = &file {
                        if let Err(e) = write_buffer(&ed, f) {
                            eprintln!("ked: {f}: {e}");
                            io_failed = true;
                        } else if allow_hooks {
                            if let Some(h) = ed.hook_cmd(HookPoint::Save) {
                                run_hook(h);
                            }
                        }
                    }
                }
                Event::Edited => {
                    if allow_hooks {
                        if let Some(h) = ed.hook_cmd(HookPoint::Edit) {
                            run_hook(h);
                        }
                    }
                }
            }
        }

        if ed.should_quit().is_some() {
            break;
        }
    }

    if io_failed {
        1
    } else {
        0
    }
}
