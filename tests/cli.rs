//! Integration tests: drive the real `ked` binary through pipes, like an
//! AI agent or a shell script would.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn tmpfile(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "ked_it_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    p
}

/// Run the binary with the given argv and stdin; KED_NO_RC keeps runs deterministic.
fn run_ked(args: &[&str], input: &str) -> (String, String, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ked"))
        .args(args)
        .env("KED_NO_RC", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ked");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

#[test]
fn version_flag_shows_credits() {
    let (o, e, c) = run_ked(&["--version"], "");
    assert_eq!(c, 0, "stderr: {e}");
    assert!(o.contains("ked"));
    assert!(o.contains("Kamaboko"));
    assert!(o.contains("MIT"));
}

#[test]
fn help_flag_lists_options_and_commands() {
    let (o, _, c) = run_ked(&["--lang", "en", "--help"], "");
    assert_eq!(c, 0);
    for needle in ["--ai-help", "--version", "--allow-hooks", "find", "config", "diff"] {
        assert!(o.contains(needle), "--help missing '{needle}'");
    }
}

#[test]
fn help_flag_localizes_to_japanese() {
    let (o, _, c) = run_ked(&["--lang", "ja", "--help"], "");
    assert_eq!(c, 0);
    assert!(o.contains("使い方") && o.contains("起動オプション"));
}

#[test]
fn ai_help_is_a_dense_spec() {
    let (o, _, c) = run_ked(&["--lang", "en", "--ai-help"], "");
    assert_eq!(c, 0);
    for needle in [
        "view", "find", "EOF", "sq", "diff", "undo", "RECOMMENDED WORKFLOW", "PIPE EXAMPLES",
        "WASM", "I/O CONTRACT", "ERROR BEHAVIOR",
    ] {
        assert!(o.contains(needle), "--ai-help missing '{needle}'");
    }
    // the recommended flow must mention the view -> find -> edit -> diff -> sq loop
    assert!(o.contains("view") && o.contains("find") && o.contains("edit"));
}

#[test]
fn ai_help_localizes_to_japanese() {
    let (o, _, c) = run_ked(&["--lang", "ja", "--ai-help"], "");
    assert_eq!(c, 0);
    assert!(o.contains("推奨手順") || o.contains("推奨"));
    assert!(o.contains("ヒアドキュメント") || o.contains("検索"));
}

#[test]
fn unknown_option_is_a_usage_error() {
    let (_, e, c) = run_ked(&["--lang", "en", "--bogus"], "");
    assert_eq!(c, 2);
    assert!(e.contains("unknown option"));
}

#[test]
fn pipe_edit_and_save_roundtrip() {
    let p = tmpfile("pipe");
    std::fs::write(&p, "alpha\nbeta\n").unwrap();
    let path = p.to_str().unwrap();
    let (o, e, c) = run_ked(&[path, "--lang", "en"], "e 2 BETA\nsq\n");
    assert_eq!(c, 0, "stderr: {e} stdout: {o}");
    assert!(o.contains("saved"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "alpha\nBETA\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_newline_escape_expands_to_two_lines() {
    let p = tmpfile("nl");
    std::fs::write(&p, "a\n").unwrap();
    let path = p.to_str().unwrap();
    // the shell receives a literal backslash-n; the core expands it
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "e 1 one\\ntwo\nsq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "one\ntwo\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_heredoc_preserves_indentation() {
    let p = tmpfile("heredoc");
    let path = p.to_str().unwrap();
    let input = "a 0 << EOF\n  server:\n    port: 8080\nEOF\nsq\n";
    let (o, e, c) = run_ked(&[path, "--lang", "en"], input);
    assert_eq!(c, 0, "stderr: {e} stdout: {o}");
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "  server:\n    port: 8080\n"
    );
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_find_lists_matches() {
    let p = tmpfile("find");
    std::fs::write(&p, "timeout=5\nother\nTIMEOUT=9\n").unwrap();
    let path = p.to_str().unwrap();
    let (o, e, c) = run_ked(&[path, "--lang", "en"], "f -i timeout\nq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert!(o.contains("1: timeout=5"), "stdout: {o}");
    assert!(o.contains("3: TIMEOUT=9"), "stdout: {o}");
    std::fs::remove_file(&p).ok();
}

#[test]
fn dirty_quit_warns_and_does_not_write() {
    let p = tmpfile("dirty");
    std::fs::write(&p, "orig\n").unwrap();
    let path = p.to_str().unwrap();
    let (o, e, c) = run_ked(&[path, "--lang", "en"], "e 1 changed\nq\n");
    assert_eq!(c, 0);
    assert!(
        o.contains("unsaved") || e.contains("unsaved"),
        "stdout: {o} stderr: {e}"
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "orig\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn strict_mode_answers_bare_question_mark() {
    let p = tmpfile("strict");
    std::fs::write(&p, "x\n").unwrap();
    let path = p.to_str().unwrap();
    let (o, _, c) = run_ked(&[path, "--lang", "en", "--strict"], "bogus\nhelp\nq\n");
    assert_eq!(c, 0);
    assert!(o.contains('?'), "stdout: {o}");
    assert!(o.contains("unknown command"), "stdout: {o}");
    std::fs::remove_file(&p).ok();
}

#[test]
fn eof_without_quit_warns_on_stderr() {
    let p = tmpfile("eof");
    std::fs::write(&p, "x\n").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "e 1 y\n");
    assert_eq!(c, 0);
    assert!(e.contains("unsaved"), "stderr: {e}");
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_quoted_and_range_replace() {
    let p = tmpfile("qr");
    std::fs::write(&p, "hello world\nold\nold\nend\n").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(
        &[path, "--lang", "en"],
        "r 1 \"hello world\" \"hi there\"\nr 2 3 old new\nsq\n",
    );
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "hi there\nnew\nnew\nend\n"
    );
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_empty_replacement_deletes_text() {
    let p = tmpfile("empty");
    std::fs::write(&p, "key: 不要な文字value\n").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "r 1 \"不要な文字\" \"\"\nsq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "key: value\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_dollar_append_and_edit_range_heredoc() {
    let p = tmpfile("dollar");
    std::fs::write(&p, "one\n").unwrap();
    let path = p.to_str().unwrap();
    // `add $` appends; `e 1 2 << EOF` replaces lines 1-2 with the block
    let input = "add $ two\ne 1 2 << EOF\nFIRST!\nSECOND!\nEOF\nsq\n";
    let (_, e, c) = run_ked(&[path, "--lang", "en"], input);
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "FIRST!\nSECOND!\n"
    );
    std::fs::remove_file(&p).ok();
}

#[test]
fn pipe_new_file_workflow() {
    let p = tmpfile("newfile");
    std::fs::remove_file(&p).ok(); // must not exist
    let path = p.to_str().unwrap();
    let (o, e, c) = run_ked(&[path, "--lang", "en"], "view\nadd $ first\nsq\n");
    assert_eq!(c, 0, "stderr: {e} stdout: {o}");
    assert!(o.contains("empty file"), "stdout: {o}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "first\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn non_utf8_file_is_refused_not_corrupted() {
    let p = tmpfile("sjis");
    // Shift_JIS bytes for "こんにちは"
    let sjis: Vec<u8> = vec![0x82, 0xB1, 0x82, 0xF1, 0x82, 0xC9, 0x82, 0xBF, 0x82, 0xCD];
    std::fs::write(&p, &sjis).unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "sq\n");
    assert_eq!(c, 1, "stderr: {e}");
    assert!(e.contains("UTF-8"), "stderr: {e}");
    // the original bytes must be untouched
    assert_eq!(std::fs::read(&p).unwrap(), sjis);
    std::fs::remove_file(&p).ok();
}

#[test]
fn crlf_file_keeps_line_endings() {
    let p = tmpfile("crlf");
    std::fs::write(&p, b"one\r\ntwo\r\n").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "e 2 TWO\nsq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"one\r\nTWO\r\n");
    std::fs::remove_file(&p).ok();
}

#[test]
fn missing_trailing_newline_is_preserved() {
    let p = tmpfile("nonl");
    std::fs::write(&p, b"one\ntwo").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "a 1 x\nsq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"one\nx\ntwo");
    std::fs::remove_file(&p).ok();
}

#[test]
fn empty_file_gets_trailing_newline() {
    let p = tmpfile("empty0");
    std::fs::write(&p, b"").unwrap();
    let path = p.to_str().unwrap();
    let (_, e, c) = run_ked(&[path, "--lang", "en"], "a $ hello\nsq\n");
    assert_eq!(c, 0, "stderr: {e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"hello\n");
    std::fs::remove_file(&p).ok();
}
