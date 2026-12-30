//! ked core: the pure text-editing engine.
//!
//! Hard rules of this module:
//! - No filesystem, no stdio, no environment, no process, no clock. Pure state in / state out.
//! - `std` only, low-allocation, low-memory data structures.
//! - Everything the outside world sees flows through [`Editor::execute`] (`&str` command in,
//!   `String` plain-text result out) plus a few explicit accessors for hosts (CLI / WASM).

use std::mem::take;

/// Crate version (pulled from Cargo.toml at compile time).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Show the whole file in `view` up to this many lines; larger files get a cursor window.
const WINDOW_MAX: usize = 40;
/// Lines shown around the cursor when windowing a large file.
const WINDOW_SPAN: usize = 30;
/// Max edit distance for the precise Myers diff in `diff` (trace memory
/// ~D² i32 = 4 MB worst case); beyond this the anchor-based (patience)
/// fallback takes over, and only a full rewrite without usable anchors
/// ends in the vague summary.
const MYERS_D_CAP: usize = 1_000;
/// Max output lines for the anchor-based fallback; beyond this only the
/// vague summary is shown.
const ANCHOR_OUTPUT_MAX: usize = 10_000;

// ---------------------------------------------------------------------------
// Language / config
// ---------------------------------------------------------------------------

/// UI language. Switchable at runtime via `config lang`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ja,
    En,
}

impl Lang {
    pub fn parse(s: &str) -> Option<Lang> {
        match s.to_ascii_lowercase().as_str() {
            "ja" | "jpn" | "日本語" => Some(Lang::Ja),
            "en" | "eng" | "english" => Some(Lang::En),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
        }
    }
}

/// Where a user-defined shell hook may fire (executed by the CLI, never by the core).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HookPoint {
    Save,
    Edit,
}

impl HookPoint {
    pub fn parse(s: &str) -> Option<HookPoint> {
        match s {
            "save" => Some(HookPoint::Save),
            "edit" => Some(HookPoint::Edit),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            HookPoint::Save => "save",
            HookPoint::Edit => "edit",
        }
    }
}

/// Editor configuration (persisted to ~/.kedrc by the CLI).
#[derive(Clone, Debug)]
pub struct Config {
    pub color: bool,
    pub lang: Lang,
    pub strict: bool,
    /// user aliases: short -> command word
    pub aliases: Vec<(String, String)>,
    /// user hooks: point -> shell command string
    pub hooks: Vec<(HookPoint, String)>,
}

/// Events the host (CLI / WASM) can react to. The core never performs I/O itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// buffer was marked saved -> host should write the file to disk
    Saved,
    /// buffer content changed -> host may run an "edit" hook
    Edited,
}

// ---------------------------------------------------------------------------
// Internal edit model
// ---------------------------------------------------------------------------

/// One atomic line change. Undo = apply the inverse, reversed, of the whole batch.
#[derive(Clone, Debug)]
enum Change {
    Ins { at: usize, text: String },
    Del { at: usize, text: String },
    Rep { at: usize, old: String, new: String },
}

/// What a heredoc block should do when its terminator arrives.
enum HeredocMode {
    /// add: insert below `start`
    Insert,
    /// edit: replace one line (end = None) or a range (end = Some) with the block
    Replace,
    /// indent: replace one line, inheriting its leading whitespace
    Indent,
}

/// Pending heredoc (`add 5 << EOF`): collect raw lines until the terminator.
struct Heredoc {
    start: usize,
    end: Option<usize>,
    mode: HeredocMode,
    term: String,
    buf: Vec<String>,
}

/// Command failure. Carries only a message key; the localized text is built in `err_text`.
enum Fail {
    Msg(&'static str),
}

impl Fail {
    fn msg(k: &'static str) -> Fail {
        Fail::Msg(k)
    }
}

fn err_text(lang: Lang, k: &str) -> String {
    let (ja, en) = match k {
        "err.unknown" => (
            "不明なコマンドです。'help' で一覧を表示できます。",
            "unknown command. See 'help'.",
        ),
        "err.args" => ("引数の数または形式が違います。", "wrong number or shape of arguments."),
        "err.line" => ("行番号が不正です。", "invalid line number."),
        "err.range" => ("範囲指定が不正です。", "invalid range."),
        "err.notfound" => ("見つかりませんでした。", "not found."),
        "err.noundo" => ("戻せる操作がありません。", "nothing to undo."),
        "err.noredo" => ("やり直せる操作がありません。", "nothing to redo."),
        "err.cfg" => ("設定の指定が不正です。", "invalid config arguments."),
        "err.emptykw" => ("検索語が空です。", "empty search keyword."),
        _ => ("エラーです。", "error."),
    };
    m2(lang, ja, en)
}

/// Bilingual inline message helper.
fn m2(lang: Lang, ja: &str, en: &str) -> String {
    match lang {
        Lang::Ja => ja.to_string(),
        Lang::En => en.to_string(),
    }
}

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

/// All accepted command words (targets for user aliases).
const WORDS: &[&str] = &[
    "view", "v", "edit", "e", "add", "a", "replace", "r", "delete", "d", "find", "f", "undo", "u",
    "redo", "diff", "config", "cfg", "save", "s", "quit", "q", "sq", "help", "h", "indent", "i",
    "tea",
];

// ---------------------------------------------------------------------------
// Editor
// ---------------------------------------------------------------------------

/// The whole editor state. Pure: give it strings, get strings back.
pub struct Editor {
    lines: Vec<String>,
    initial: Vec<String>,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    cursor: usize,
    quit: Option<bool>,
    cfg: Config,
    heredoc: Option<Heredoc>,
    last_error: Option<String>,
    events: Vec<Event>,
    path: Option<String>,
    hooks_allowed: bool,
    /// line-ending style sniffed at load time (true = CRLF), kept on save
    crlf: bool,
    /// whether the loaded text ended with a newline, kept on save
    trailing_newline: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            lines: Vec::new(),
            initial: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            cursor: 1,
            quit: None,
            cfg: Config {
                color: false,
                lang: Lang::Ja,
                strict: false,
                aliases: Vec::new(),
                hooks: Vec::new(),
            },
            heredoc: None,
            last_error: None,
            events: Vec::new(),
            path: None,
            hooks_allowed: true,
            crlf: false,
            trailing_newline: true,
        }
    }

    // -- host accessors ------------------------------------------------------

    /// Replace the whole buffer (used at startup / by `ked_load`).
    pub fn load_str(&mut self, s: &str) {
        self.lines = s.lines().map(|l| l.to_string()).collect();
        self.crlf = s.contains("\r\n");
        // an empty buffer gains a trailing newline (Unix convention for new
        // files); otherwise preserve exactly what was loaded
        self.trailing_newline = self.lines.is_empty() || s.ends_with('\n');
        self.initial = self.lines.clone();
        self.undo.clear();
        self.redo.clear();
        self.heredoc = None;
        self.last_error = None;
        self.events.clear();
        self.cursor = 1;
        self.quit = None;
    }

    /// Current buffer serialized as UTF-8 text (host writes it to disk / memory).
    /// The line-ending style sniffed at load time is preserved.
    pub fn content(&self) -> String {
        let sep = if self.crlf { "\r\n" } else { "\n" };
        if self.lines.is_empty() {
            return String::new();
        }
        let mut s = String::with_capacity(self.lines.iter().map(|l| l.len() + 2).sum());
        for l in &self.lines {
            s.push_str(l);
            s.push_str(sep);
        }
        if !self.trailing_newline {
            s.truncate(s.len() - sep.len());
        }
        s
    }

    /// Line-ending style sniffed at load time (true = CRLF, false = LF).
    pub fn uses_crlf(&self) -> bool {
        self.crlf
    }

    /// Whether the loaded text ended with a newline (preserved on save).
    pub fn has_trailing_newline(&self) -> bool {
        self.trailing_newline
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn is_dirty(&self) -> bool {
        self.lines != self.initial
    }

    /// `Some(force)` once a quit command was accepted.
    pub fn should_quit(&self) -> Option<bool> {
        self.quit
    }

    pub fn in_heredoc(&self) -> bool {
        self.heredoc.is_some()
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        take(&mut self.events)
    }

    pub fn set_path(&mut self, p: Option<String>) {
        self.path = p;
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn set_hooks_allowed(&mut self, b: bool) {
        self.hooks_allowed = b;
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.cfg
    }

    pub fn hook_cmd(&self, p: HookPoint) -> Option<&str> {
        self.cfg
            .hooks
            .iter()
            .find(|(h, _)| *h == p)
            .map(|(_, c)| c.as_str())
    }

    fn push_event(&mut self, e: Event) {
        if self.events.len() < 64 {
            self.events.push(e);
        }
    }

    // -- command entry point ---------------------------------------------------

    /// Execute one command line, return the plain-text response ("" = accepted, silent).
    pub fn execute(&mut self, raw: &str) -> String {
        if self.heredoc.is_some() {
            return self.feed_heredoc(raw);
        }
        let line = raw.trim_end_matches(&['\r', '\n'][..]).trim();
        if line.is_empty() {
            return String::new();
        }
        let (word, args) = take_token(line);
        let word = self.resolve_alias(word);
        let res = self.dispatch(&word, args);
        self.finish(res)
    }

    fn finish(&mut self, res: Result<String, Fail>) -> String {
        match res {
            Ok(s) => {
                self.last_error = None;
                s
            }
            Err(Fail::Msg(k)) => {
                let text = err_text(self.cfg.lang, k);
                self.last_error = Some(text.clone());
                if self.cfg.strict {
                    "?".to_string()
                } else {
                    text
                }
            }
        }
    }

    fn feed_heredoc(&mut self, raw: &str) -> String {
        let line = raw.trim_end_matches(&['\r', '\n'][..]);
        let term = self.heredoc.as_ref().unwrap().term.clone();
        if line.trim_end() == term {
            let hd = self.heredoc.take().unwrap();
            let res = match hd.mode {
                HeredocMode::Insert => self.commit_insert(hd.start, hd.buf),
                HeredocMode::Replace => match hd.end {
                    None => self.apply_edit_block(hd.start, hd.buf),
                    Some(end) => self.apply_replace_range(hd.start, end, hd.buf),
                },
                HeredocMode::Indent => self.apply_indent_block(hd.start, hd.buf),
            };
            self.finish(res)
        } else {
            // keep the line verbatim (leading indentation is significant, e.g. YAML)
            self.heredoc.as_mut().unwrap().buf.push(line.to_string());
            String::new()
        }
    }

    fn resolve_alias(&self, word: &str) -> String {
        match self.cfg.aliases.iter().find(|(s, _)| s == word) {
            Some((_, full)) => full.clone(),
            None => word.to_string(),
        }
    }

    fn dispatch(&mut self, w: &str, args: &str) -> Result<String, Fail> {
        match w {
            "view" | "v" => self.cmd_view(args),
            "edit" | "e" => self.cmd_edit(args),
            "add" | "a" => self.cmd_add(args),
            "replace" | "r" => self.cmd_replace(args),
            "delete" | "d" => self.cmd_delete(args),
            "find" | "f" => self.cmd_find(args),
            "undo" | "u" => self.cmd_undo(),
            "redo" => self.cmd_redo(),
            "diff" => self.cmd_diff(),
            "config" | "cfg" => self.cmd_config(args),
            "save" | "s" => self.cmd_save(),
            "quit" | "q" => self.cmd_quit(false),
            "q!" | "quit!" => self.cmd_quit(true),
            "sq" => self.cmd_sq(),
            "indent" | "i" => self.cmd_indent(args),
            "tea" => Ok(self.cmd_tea()),
            "help" | "h" => Ok(self.cmd_help()),
            _ => Err(Fail::msg("err.unknown")),
        }
    }

    // -- change application ----------------------------------------------------

    fn apply(&mut self, c: &Change) {
        match *c {
            Change::Ins { at, ref text } => self.lines.insert(at, text.clone()),
            Change::Del { at, .. } => {
                self.lines.remove(at);
            }
            Change::Rep { at, ref new, .. } => self.lines[at] = new.clone(),
        }
    }

    fn apply_inv(&mut self, c: &Change) {
        match *c {
            Change::Ins { at, .. } => {
                self.lines.remove(at);
            }
            Change::Del { at, ref text } => self.lines.insert(at, text.clone()),
            Change::Rep { at, ref old, .. } => self.lines[at] = old.clone(),
        }
    }

    fn commit(&mut self, batch: Vec<Change>) {
        for c in &batch {
            self.apply(c);
        }
        self.undo.push(batch);
        self.redo.clear();
        self.push_event(Event::Edited);
    }

    /// Insert `items` below 1-based line `target` (0 = top). Single undo step.
    fn commit_insert(&mut self, target: usize, items: Vec<String>) -> Result<String, Fail> {
        if target > self.lines.len() {
            return Err(Fail::msg("err.line"));
        }
        let items = if items.is_empty() {
            vec![String::new()]
        } else {
            items
        };
        let at = target;
        let mut batch = Vec::with_capacity(items.len());
        for (k, t) in items.iter().enumerate() {
            batch.push(Change::Ins {
                at: at + k,
                text: t.clone(),
            });
        }
        self.commit(batch);
        self.cursor = at + items.len();
        let n = items.len();
        let at1 = at + 1;
        Ok(m2(
            self.cfg.lang,
            &format!("{n} 行を挿入しました（{at1} 行目以降）"),
            &format!("inserted {n} line(s) at line {at1}"),
        ))
    }

    /// Replace 1-based line `ln` with the block `parts` (1..n lines). Single undo step.
    fn apply_edit_block(&mut self, ln: usize, parts: Vec<String>) -> Result<String, Fail> {
        if ln == 0 || ln > self.lines.len() {
            return Err(Fail::msg("err.line"));
        }
        let parts = if parts.is_empty() {
            vec![String::new()]
        } else {
            parts
        };
        let idx = ln - 1;
        let old = self.lines[idx].clone();
        let mut batch = Vec::with_capacity(parts.len());
        batch.push(Change::Rep {
            at: idx,
            old,
            new: parts[0].clone(),
        });
        for (k, t) in parts[1..].iter().enumerate() {
            batch.push(Change::Ins {
                at: idx + 1 + k,
                text: t.clone(),
            });
        }
        self.commit(batch);
        self.cursor = idx + parts.len();
        let n = parts.len();
        Ok(m2(
            self.cfg.lang,
            &format!("行を書き換えました: {ln} 行目（{n} 行）"),
            &format!("rewrote line {ln} ({n} line(s))"),
        ))
    }

    /// Replace the range `start..=end` with the block `parts` (empty = delete the range).
    fn apply_replace_range(
        &mut self,
        start: usize,
        end: usize,
        parts: Vec<String>,
    ) -> Result<String, Fail> {
        let len = self.lines.len();
        if start == 0 || start > len || end < start || end > len {
            return Err(Fail::msg("err.range"));
        }
        let idx = start - 1;
        let count = end - start + 1;
        let mut batch: Vec<Change> = Vec::with_capacity(count + parts.len());
        for k in 0..count {
            batch.push(Change::Del {
                at: idx,
                text: self.lines[idx + k].clone(),
            });
        }
        for (k, t) in parts.iter().enumerate() {
            batch.push(Change::Ins {
                at: idx + k,
                text: t.clone(),
            });
        }
        self.commit(batch);
        self.cursor = if parts.is_empty() {
            start.saturating_sub(1).max(1)
        } else {
            idx + parts.len()
        };
        let n = parts.len();
        Ok(if parts.is_empty() {
            m2(
                self.cfg.lang,
                &format!("{start}〜{end} 行目を削除しました"),
                &format!("deleted lines {start}-{end}"),
            )
        } else {
            m2(
                self.cfg.lang,
                &format!("{start}〜{end} 行目を {n} 行で置き換えました"),
                &format!("replaced lines {start}-{end} with {n} line(s)"),
            )
        })
    }

    /// `indent <line> <text>`: keep the line's leading whitespace, rewrite the rest.
    /// Extra leading spaces typed in the text are preserved (relative indentation).
    fn apply_indent_block(&mut self, ln: usize, parts: Vec<String>) -> Result<String, Fail> {
        if parts.len() == 1 && parts[0].is_empty() {
            return Err(Fail::msg("err.args"));
        }
        let ws: String = self.lines[ln - 1].chars().take_while(|c| c.is_whitespace()).collect();
        let parts: Vec<String> = parts.into_iter().map(|p| format!("{ws}{p}")).collect();
        self.apply_edit_block(ln, parts)
    }

    fn cmd_indent(&mut self, args: &str) -> Result<String, Fail> {
        let (tok, rest) = take_token(args);
        if tok.is_empty() {
            return Err(Fail::msg("err.args"));
        }
        let spec = parse_line_spec(tok)?;
        let ln = resolve_spec(spec, self.lines.len(), false)?;
        if ln == 0 || ln > self.lines.len() {
            return Err(Fail::msg("err.line"));
        }
        if let Some(term) = parse_heredoc(rest)? {
            self.heredoc = Some(Heredoc {
                start: ln,
                end: None,
                mode: HeredocMode::Indent,
                term,
                buf: Vec::new(),
            });
            return Ok(self.heredoc_start_msg());
        }
        self.apply_indent_block(ln, expand_newlines(rest))
    }

    // -- commands ----------------------------------------------------------------

    fn cmd_view(&mut self, args: &str) -> Result<String, Fail> {
        let n = self.lines.len();
        let toks: Vec<&str> = args.split_whitespace().collect();
        let (s, e) = match toks.len() {
            0 => {
                if n == 0 {
                    return Ok(m2(self.cfg.lang, "（空のファイル）", "(empty file)"));
                }
                if n > WINDOW_MAX {
                    // window around the cursor
                    let e0 = (self.cursor.max(1) + WINDOW_SPAN / 2 - 1).min(n);
                    let s0 = e0.saturating_sub(WINDOW_SPAN - 1).max(1);
                    (s0, (s0 + WINDOW_SPAN - 1).min(n))
                } else {
                    (1, n)
                }
            }
            1 => {
                let x = resolve_spec(parse_line_spec(toks[0])?, n, false)?;
                if x == 0 || x > n {
                    return Err(Fail::msg("err.line"));
                }
                (x, x)
            }
            2 => {
                let a = resolve_spec(parse_line_spec(toks[0])?, n, false)?;
                let b = resolve_spec(parse_line_spec(toks[1])?, n, false)?;
                if a == 0 || b < a || b > n {
                    return Err(Fail::msg("err.range"));
                }
                (a, b)
            }
            _ => return Err(Fail::msg("err.args")),
        };
        self.cursor = e;
        let w = n.to_string().len();
        let mut out: Vec<String> = Vec::with_capacity(e - s + 2);
        for i in s..=e {
            out.push(self.render_line(i, &self.lines[i - 1], w));
        }
        if toks.is_empty() && n > WINDOW_MAX {
            out.push(match self.cfg.lang {
                Lang::Ja => format!(
                    "（{}〜{} 行目を表示中／全 {} 行。全表示は view 1 {}）",
                    s, e, n, n
                ),
                Lang::En => format!(
                    "(showing lines {}-{} of {} — 'view 1 {}' for all)",
                    s, e, n, n
                ),
            });
        }
        Ok(out.join("\n"))
    }

    fn render_line(&self, n: usize, text: &str, w: usize) -> String {
        if !self.cfg.color {
            return format!("{n:>w$}: {text}");
        }
        let num = format!("\x1b[2m{n:>w$}\x1b[0m: ");
        format!("{num}{}", self.paint_body(text))
    }

    /// Minimal syntax hint coloring (comments / key-value). Only when color is on.
    fn paint_body(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        if text.starts_with('#') || text.starts_with("//") {
            return format!("\x1b[32m{text}\x1b[0m");
        }
        if let Some(i) = text.find(&[':', '='][..]) {
            if i > 0 && i <= 48 && !text[..i].contains(char::is_whitespace) {
                return format!("\x1b[33m{}\x1b[0m{}", &text[..=i], &text[i + 1..]);
            }
        }
        text.to_string()
    }

    fn paint_diff(&self, sign: char, text: &str) -> String {
        if self.cfg.color {
            let c = if sign == '-' { "\x1b[31m" } else { "\x1b[32m" };
            format!("{c}{sign}{text}\x1b[0m")
        } else {
            format!("{sign}{text}")
        }
    }

    fn cmd_edit(&mut self, args: &str) -> Result<String, Fail> {
        let (tok1, rest) = take_token(args);
        if tok1.is_empty() {
            return Err(Fail::msg("err.args"));
        }
        let spec1 = parse_line_spec(tok1)?;
        let n = self.lines.len();
        let start = resolve_spec(spec1, n, false)?;
        if start == 0 || start > n {
            return Err(Fail::msg("err.line"));
        }
        // e N << EOF — replace one line with a heredoc block
        if let Some(term) = parse_heredoc(rest)? {
            self.heredoc = Some(Heredoc {
                start,
                end: None,
                mode: HeredocMode::Replace,
                term,
                buf: Vec::new(),
            });
            return Ok(self.heredoc_start_msg());
        }
        // e N M << EOF — replace the range with a heredoc block
        let (tok2, rest2) = take_token(rest);
        if !tok2.is_empty() {
            if let Ok(spec2) = parse_line_spec(tok2) {
                if let Some(term) = parse_heredoc(rest2)? {
                    let end = resolve_spec(spec2, n, false)?;
                    if end < start || end > n {
                        return Err(Fail::msg("err.range"));
                    }
                    self.heredoc = Some(Heredoc {
                        start,
                        end: Some(end),
                        mode: HeredocMode::Replace,
                        term,
                        buf: Vec::new(),
                    });
                    return Ok(self.heredoc_start_msg());
                }
            }
        }
        // plain verbatim text (kept as-is, so text may start with a digit)
        self.apply_edit_block(start, expand_newlines(rest))
    }

    fn cmd_add(&mut self, args: &str) -> Result<String, Fail> {
        let (tok, rest) = take_token(args);
        if tok.is_empty() {
            return Err(Fail::msg("err.args"));
        }
        let spec = parse_line_spec(tok)?;
        let ln = resolve_spec(spec, self.lines.len(), true)?;
        if ln > self.lines.len() {
            return Err(Fail::msg("err.line"));
        }
        if let Some(term) = parse_heredoc(rest)? {
            self.heredoc = Some(Heredoc {
                start: ln,
                end: None,
                mode: HeredocMode::Insert,
                term,
                buf: Vec::new(),
            });
            return Ok(self.heredoc_start_msg());
        }
        self.commit_insert(ln, expand_newlines(rest))
    }

    fn heredoc_start_msg(&self) -> String {
        let t = self.heredoc.as_ref().unwrap().term.clone();
        m2(
            self.cfg.lang,
            &format!("複数行入力モード: 単独行の '{t}' で終了します"),
            &format!("multi-line mode: finish with a lone '{t}' line"),
        )
    }

    fn cmd_replace(&mut self, args: &str) -> Result<String, Fail> {
        let toks = split_args(args)?;
        if toks.is_empty() || toks.len() > 4 {
            return Err(Fail::msg("err.args"));
        }
        let lang = self.cfg.lang;
        let replaced_msg = |count: usize| {
            m2(
                lang,
                &format!("置換しました: {count} 件"),
                &format!("replaced {count} occurrence(s)"),
            )
        };
        let target = toks[0].clone();
        if target == "all" || target == "*" {
            if toks.len() < 2 || toks.len() > 3 {
                return Err(Fail::msg("err.args"));
            }
            let old = toks[1].clone();
            let new = if toks.len() == 3 {
                toks[2].clone()
            } else {
                String::new()
            };
            if old.is_empty() {
                return Err(Fail::msg("err.args"));
            }
            let snapshot = self.lines.clone();
            let mut batch: Vec<Change> = Vec::new();
            let mut count = 0usize;
            for (i, l) in snapshot.iter().enumerate() {
                if l.contains(old.as_str()) {
                    count += l.matches(old.as_str()).count();
                    batch.push(Change::Rep {
                        at: i,
                        old: l.clone(),
                        new: l.replace(old.as_str(), new.as_str()),
                    });
                }
            }
            if batch.is_empty() {
                return Err(Fail::msg("err.notfound"));
            }
            self.commit(batch);
            return Ok(replaced_msg(count));
        }
        let spec1 = parse_line_spec(&target)?;
        match toks.len() {
            // r <line> <old> [new]
            2 | 3 => {
                let start = resolve_spec(spec1, self.lines.len(), false)?;
                if start == 0 || start > self.lines.len() {
                    return Err(Fail::msg("err.line"));
                }
                let old = toks[1].clone();
                let new = if toks.len() == 3 {
                    toks[2].clone()
                } else {
                    String::new()
                };
                if old.is_empty() {
                    return Err(Fail::msg("err.args"));
                }
                let idx = start - 1;
                if !self.lines[idx].contains(old.as_str()) {
                    return Err(Fail::msg("err.notfound"));
                }
                let count = self.lines[idx].matches(old.as_str()).count();
                let batch = vec![Change::Rep {
                    at: idx,
                    old: self.lines[idx].clone(),
                    new: self.lines[idx].replace(old.as_str(), new.as_str()),
                }];
                self.commit(batch);
                self.cursor = start;
                Ok(replaced_msg(count))
            }
            // r <start> <end> <old> <new> — range replace
            4 => {
                let spec2 = parse_line_spec(&toks[1]).map_err(|_| Fail::msg("err.args"))?;
                let start = resolve_spec(spec1, self.lines.len(), false)?;
                let end = resolve_spec(spec2, self.lines.len(), false)?;
                if start == 0 || end < start || end > self.lines.len() {
                    return Err(Fail::msg("err.range"));
                }
                let old = toks[2].clone();
                let new = toks[3].clone();
                if old.is_empty() {
                    return Err(Fail::msg("err.args"));
                }
                let snapshot = self.lines.clone();
                let mut batch: Vec<Change> = Vec::new();
                let mut count = 0usize;
                for i in (start - 1)..end {
                    let l = &snapshot[i];
                    if l.contains(old.as_str()) {
                        count += l.matches(old.as_str()).count();
                        batch.push(Change::Rep {
                            at: i,
                            old: l.clone(),
                            new: l.replace(old.as_str(), new.as_str()),
                        });
                    }
                }
                if batch.is_empty() {
                    return Err(Fail::msg("err.notfound"));
                }
                self.commit(batch);
                self.cursor = end;
                Ok(replaced_msg(count))
            }
            _ => Err(Fail::msg("err.args")),
        }
    }

    fn cmd_delete(&mut self, args: &str) -> Result<String, Fail> {
        let toks: Vec<&str> = args.split_whitespace().collect();
        let n = self.lines.len();
        let (a, b) = match toks.len() {
            1 => {
                let x = resolve_spec(parse_line_spec(toks[0])?, n, false)?;
                (x, x)
            }
            2 => {
                let x = resolve_spec(parse_line_spec(toks[0])?, n, false)?;
                let y = resolve_spec(parse_line_spec(toks[1])?, n, false)?;
                (x, y)
            }
            _ => return Err(Fail::msg("err.args")),
        };
        if a == 0 || b < a || b > self.lines.len() {
            return Err(Fail::msg("err.range"));
        }
        let count = b - a + 1;
        // All deletions at the same index: forward-apply removes successive lines,
        // and the reversed inverse batch restores them in the original order.
        let mut batch = Vec::with_capacity(count);
        for k in 0..count {
            batch.push(Change::Del {
                at: a - 1,
                text: self.lines[a - 1 + k].clone(),
            });
        }
        self.commit(batch);
        self.cursor = if a > 1 { a - 1 } else { 1 };
        Ok(m2(
            self.cfg.lang,
            &format!("{count} 行を削除しました（{a} 行目から）"),
            &format!("deleted {count} line(s) from line {a}"),
        ))
    }

    fn cmd_find(&mut self, args: &str) -> Result<String, Fail> {
        let args = args.trim();
        let (ci, kw_raw) = if args == "-i" {
            (true, "")
        } else if let Some(r) = args.strip_prefix("-i ") {
            (true, r.trim())
        } else {
            (false, args)
        };
        let kw = parse_quoted_keyword(kw_raw)?;
        if kw.is_empty() {
            return Err(Fail::msg("err.emptykw"));
        }
        let needle;
        if ci {
            needle = kw.to_ascii_lowercase();
        } else {
            needle = kw.clone();
        }
        let mut out: Vec<String> = Vec::new();
        let mut last = 0usize;
        for (i, l) in self.lines.iter().enumerate() {
            let hit = if ci {
                l.to_ascii_lowercase().contains(&needle)
            } else {
                l.contains(kw.as_str())
            };
            if hit {
                last = i + 1;
                out.push(format!("{}: {}", i + 1, l));
            }
        }
        if out.is_empty() {
            return Err(Fail::msg("err.notfound"));
        }
        self.cursor = last;
        Ok(out.join("\n"))
    }

    fn cmd_undo(&mut self) -> Result<String, Fail> {
        match self.undo.pop() {
            None => Err(Fail::msg("err.noundo")),
            Some(batch) => {
                for c in batch.iter().rev() {
                    self.apply_inv(c);
                }
                self.redo.push(batch);
                self.push_event(Event::Edited);
                Ok(m2(self.cfg.lang, "元に戻しました。", "undone."))
            }
        }
    }

    fn cmd_redo(&mut self) -> Result<String, Fail> {
        match self.redo.pop() {
            None => Err(Fail::msg("err.noredo")),
            Some(batch) => {
                for c in &batch {
                    self.apply(c);
                }
                self.undo.push(batch);
                self.push_event(Event::Edited);
                Ok(m2(self.cfg.lang, "やり直しました。", "redone."))
            }
        }
    }

    /// Line diff: trim the common prefix/suffix, then run Myers O(ND) over the
    /// edited middle so only truly changed lines appear — even for scattered
    /// edits in large files. When the edit distance exceeds MYERS_D_CAP, the
    /// anchor-based (patience-style) fallback splits the middle at unique
    /// common lines and diffs each segment precisely; only a full rewrite
    /// without usable anchors ends in the vague summary.
    fn cmd_diff(&self) -> Result<String, Fail> {
        let old = &self.initial;
        let new = &self.lines;
        if old == new {
            return Ok(m2(self.cfg.lang, "変更はありません。", "no changes."));
        }
        let min = old.len().min(new.len());
        let mut p = 0;
        while p < min && old[p] == new[p] {
            p += 1;
        }
        let mut s = 0;
        while s < min - p && old[old.len() - 1 - s] == new[new.len() - 1 - s] {
            s += 1;
        }
        let a = &old[p..old.len() - s];
        let b = &new[p..new.len() - s];
        let mut out: Vec<String> = Vec::new();
        let precise = if a.is_empty() {
            for l in b {
                out.push(self.paint_diff('+', l));
            }
            true
        } else if b.is_empty() {
            for l in a {
                out.push(self.paint_diff('-', l));
            }
            true
        } else {
            self.myers_diff(a, b, &mut out)
        };
        if !precise {
            out.clear();
            let anchored = self.anchored_diff(a, b, &mut out);
            match anchored {
                Some(exact) if out.len() <= ANCHOR_OUTPUT_MAX => {
                    if !exact {
                        out.push(m2(
                            self.cfg.lang,
                            "（変更が多いため簡易差分で表示しています）",
                            "(approximated diff: too many changes for precise matching)",
                        ));
                    }
                }
                _ => {
                    out.clear();
                    out.push(m2(
                        self.cfg.lang,
                        "差分が大きすぎて正確に表示できません（少なくとも1000行以上の変更があります）。'view' で確認してください。",
                        "diff too large to display precisely (at least 1000 changed lines) - use 'view' to inspect.",
                    ));
                }
            }
        }
        Ok(out.join("\n"))
    }

    /// Anchor-based (patience-style) fallback used when the middle is too
    /// large for Myers' D-cap: split both sides at lines that appear exactly
    /// once in each and common to both, then diff each segment precisely.
    /// Returns None when there are no usable anchors. `exact` is false when
    /// any segment exceeded the Myers cap and was rendered crudely.
    fn anchored_diff(&self, a: &[String], b: &[String], out: &mut Vec<String>) -> Option<bool> {
        use std::collections::HashMap;
        let mut ca: HashMap<&str, i32> = HashMap::new();
        for l in a {
            *ca.entry(l.as_str()).or_insert(0) += 1;
        }
        let mut cb: HashMap<&str, i32> = HashMap::new();
        let mut pb: HashMap<&str, usize> = HashMap::new();
        for (j, l) in b.iter().enumerate() {
            *cb.entry(l.as_str()).or_insert(0) += 1;
            pb.insert(l.as_str(), j);
        }
        // candidate anchors: lines unique in a AND unique in b
        let mut cand: Vec<(usize, usize)> = Vec::new();
        for (i, l) in a.iter().enumerate() {
            if ca[l.as_str()] == 1 {
                if let Some(&j) = pb.get(l.as_str()) {
                    if cb[l.as_str()] == 1 {
                        cand.push((i, j));
                    }
                }
            }
        }
        if cand.is_empty() {
            return None;
        }
        // longest increasing subsequence of a-positions (candidates are
        // ordered by b-position), so the chosen anchors increase in both files
        cand.sort_by_key(|c| c.1);
        let mut tail: Vec<usize> = Vec::new();
        let mut prev: Vec<Option<usize>> = vec![None; cand.len()];
        for (idx, c) in cand.iter().enumerate() {
            let p = tail
                .binary_search_by(|t| cand[*t].0.cmp(&c.0))
                .unwrap_or_else(|p| p);
            if p == tail.len() {
                tail.push(idx);
            } else {
                tail[p] = idx;
            }
            prev[idx] = p.checked_sub(1).map(|q| tail[q]);
        }
        let mut anchors: Vec<(usize, usize)> = Vec::new();
        let mut cur = tail.last().copied();
        while let Some(ci) = cur {
            anchors.push(cand[ci]);
            cur = prev[ci];
        }
        anchors.reverse();
        // diff each segment between consecutive anchors
        let (mut pa, mut pb) = (0usize, 0usize);
        let mut exact = true;
        for (ia, ib) in &anchors {
            self.emit_segment(&a[pa..*ia], &b[pb..*ib], out, &mut exact);
            pa = *ia + 1;
            pb = *ib + 1;
        }
        self.emit_segment(&a[pa..], &b[pb..], out, &mut exact);
        Some(exact)
    }

    /// Emit one anchor-bounded segment: pure adds/dels when one side is
    /// empty, otherwise Myers — falling back to the crude whole-segment
    /// report (and marking the result inexact) when the segment exceeds the
    /// Myers cap.
    fn emit_segment(&self, seg_a: &[String], seg_b: &[String], out: &mut Vec<String>, exact: &mut bool) {
        if seg_a.is_empty() {
            for l in seg_b {
                out.push(self.paint_diff('+', l));
            }
        } else if seg_b.is_empty() {
            for l in seg_a {
                out.push(self.paint_diff('-', l));
            }
        } else if !self.myers_diff(seg_a, seg_b, out) {
            for l in seg_a {
                out.push(self.paint_diff('-', l));
            }
            for l in seg_b {
                out.push(self.paint_diff('+', l));
            }
            *exact = false;
        }
    }

    /// Myers O(ND) shortest-edit diff over the edited middle, emitted in
    /// document order (deletions before insertions at each edit point).
    /// Returns false when the edit distance exceeds MYERS_D_CAP, leaving
    /// `out` untouched.
    fn myers_diff(&self, a: &[String], b: &[String], out: &mut Vec<String>) -> bool {
        let n = a.len() as i32;
        let m = b.len() as i32;
        let off = MYERS_D_CAP as i32 + 1;
        let mut v = vec![0i32; 2 * MYERS_D_CAP + 3];
        let mut trace: Vec<Vec<i32>> = Vec::new();
        let max_d = n + m;
        let mut found: i32 = -1;
        'search: for d in 0..=max_d {
            if d as usize > MYERS_D_CAP {
                return false;
            }
            // snapshot the pre-step values (window [-d, d]) for backtracking
            let mut snap = vec![0i32; (2 * d + 1) as usize];
            for k in -d..=d {
                snap[(k + d) as usize] = v[(k + off) as usize];
            }
            trace.push(snap);
            for k in (-d..=d).rev().step_by(2) {
                let mut x =
                    if k == -d || (k != d && v[(k - 1 + off) as usize] < v[(k + 1 + off) as usize])
                    {
                        v[(k + 1 + off) as usize]
                    } else {
                        v[(k - 1 + off) as usize] + 1
                    };
                let mut y = x - k;
                while x < n && y < m && a[x as usize] == b[y as usize] {
                    x += 1;
                    y += 1;
                }
                v[(k + off) as usize] = x;
                if x >= n && y >= m {
                    found = d;
                    break 'search;
                }
            }
        }
        if found < 0 {
            return false; // unreachable: a != b always has an edit script
        }
        // backtrack
        let mut edits: Vec<(char, usize)> = Vec::new();
        let (mut x, mut y) = (n, m);
        for d in (1..=found).rev() {
            let snap = &trace[d as usize];
            let k = x - y;
            let (prev_x, prev_y);
            if k == -d || (k != d && snap[(k - 1 + d) as usize] < snap[(k + 1 + d) as usize]) {
                prev_x = snap[(k + 1 + d) as usize];
                prev_y = prev_x - (k + 1);
            } else {
                prev_x = snap[(k - 1 + d) as usize];
                prev_y = prev_x - (k - 1);
            }
            while x > prev_x && y > prev_y {
                x -= 1;
                y -= 1;
            }
            if x == prev_x {
                edits.push(('+', prev_y as usize));
            } else {
                edits.push(('-', prev_x as usize));
            }
            x = prev_x;
            y = prev_y;
        }
        while x > 0 && y > 0 {
            x -= 1;
            y -= 1;
        }
        edits.reverse();
        for (sign, idx) in edits {
            if sign == '-' {
                out.push(self.paint_diff('-', &a[idx]));
            } else {
                out.push(self.paint_diff('+', &b[idx]));
            }
        }
        true
    }

    fn cmd_save(&mut self) -> Result<String, Fail> {
        self.initial = self.lines.clone();
        self.push_event(Event::Saved);
        let out = match &self.path {
            Some(p) => m2(
                self.cfg.lang,
                &format!("保存しました: {p}"),
                &format!("saved: {p}"),
            ),
            None => m2(
                self.cfg.lang,
                "保存しました（メモリ上のバッファ）",
                "saved (in-memory buffer)",
            ),
        };
        Ok(out)
    }

    fn cmd_quit(&mut self, force: bool) -> Result<String, Fail> {
        if !force && self.is_dirty() {
            return Ok(m2(
                self.cfg.lang,
                "警告: 未保存の変更があります（'sq' で保存して終了、'q!' で破棄して終了）",
                "warning: unsaved changes (use 'sq' to save & quit, 'q!' to discard)",
            ));
        }
        self.quit = Some(force);
        Ok(m2(self.cfg.lang, "終了します。", "bye."))
    }

    fn cmd_sq(&mut self) -> Result<String, Fail> {
        let saved = self.cmd_save()?;
        self.quit = Some(false);
        Ok(format!(
            "{saved}\n{}",
            m2(self.cfg.lang, "終了します。", "bye.")
        ))
    }

    /// Easter egg: HTCPCP (RFC 2324) — this editor refuses to brew coffee.
    /// Undocumented on purpose; only `--ai-help` hints at it.
    fn cmd_tea(&self) -> String {
        let body = m2(
            self.cfg.lang,
            "このエディタはティーポットです。コーヒーは淹れられません（短くてずんぐりしています）。",
            "I'm a teapot. This editor does not brew coffee. (The resulting entity body may be short and stout.)",
        );
        format!(
            "HTTP/1.1 418 I'm a teapot\r\nServer: ked/{VERSION} (HTCPCP/1.0)\r\nContent-Type: text/plain\r\n\r\n{body}\n"
        )
    }

    fn cmd_help(&mut self) -> String {
        let mut out = String::new();
        if let Some(e) = self.last_error.take() {
            out.push_str(&m2(
                self.cfg.lang,
                &format!("直前のエラー: {e}"),
                &format!("last error: {e}"),
            ));
            out.push_str("\n\n");
        }
        out.push_str(match self.cfg.lang {
            Lang::Ja => HELP_JA,
            Lang::En => HELP_EN,
        });
        out
    }

    // -- config -----------------------------------------------------------------

    fn cmd_config(&mut self, args: &str) -> Result<String, Fail> {
        let (sub, rest) = take_token(args);
        match sub {
            "" | "list" => Ok(self.cfg_list()),
            "color" | "lang" | "strict" => {
                let v = rest.trim();
                if v.is_empty() {
                    let cur = match sub {
                        "color" => on_off(self.cfg.color).to_string(),
                        "strict" => on_off(self.cfg.strict).to_string(),
                        _ => self.cfg.lang.as_str().to_string(),
                    };
                    return Ok(format!("{sub}: {cur}"));
                }
                self.cfg_set(sub, v)?;
                Ok(m2(
                    self.cfg.lang,
                    &format!("設定を変更しました: {sub} = {v}"),
                    &format!("config updated: {sub} = {v}"),
                ))
            }
            "alias" => self.cfg_alias(rest),
            "hook" => self.cfg_hook(rest),
            _ => Err(Fail::msg("err.cfg")),
        }
    }

    fn cfg_set(&mut self, k: &str, v: &str) -> Result<(), Fail> {
        match k {
            "color" => {
                self.cfg.color = match v {
                    "on" => true,
                    "off" => false,
                    _ => return Err(Fail::msg("err.cfg")),
                };
            }
            "strict" => {
                self.cfg.strict = match v {
                    "on" => true,
                    "off" => false,
                    _ => return Err(Fail::msg("err.cfg")),
                };
            }
            "lang" => {
                self.cfg.lang = Lang::parse(v).ok_or(Fail::msg("err.cfg"))?;
            }
            _ => return Err(Fail::msg("err.cfg")),
        }
        Ok(())
    }

    fn cfg_alias(&mut self, rest: &str) -> Result<String, Fail> {
        let (short, r) = take_token(rest);
        if short.is_empty() {
            return Ok(self.aliases_list());
        }
        let full = r.trim();
        if full.is_empty() {
            return Ok(match self.cfg.aliases.iter().find(|(s, _)| s == short) {
                Some((_, f)) => format!("{short} = {f}"),
                None => m2(self.cfg.lang, "（未登録）", "(not set)"),
            });
        }
        if full == "off" || full == "del" || full == "remove" {
            self.cfg.aliases.retain(|(s, _)| s != short);
            return Ok(m2(
                self.cfg.lang,
                &format!("エイリアスを削除しました: {short}"),
                &format!("alias removed: {short}"),
            ));
        }
        self.alias_set(short, full)?;
        Ok(m2(
            self.cfg.lang,
            &format!("エイリアスを登録しました: {short} = {full}"),
            &format!("alias set: {short} = {full}"),
        ))
    }

    fn alias_set(&mut self, short: &str, full: &str) -> Result<(), Fail> {
        if short.chars().any(char::is_whitespace)
            || WORDS.contains(&short)
            || !WORDS.contains(&full)
        {
            return Err(Fail::msg("err.cfg"));
        }
        self.cfg.aliases.retain(|(s, _)| s != short);
        self.cfg.aliases.push((short.to_string(), full.to_string()));
        Ok(())
    }

    fn aliases_list(&self) -> String {
        if self.cfg.aliases.is_empty() {
            return m2(self.cfg.lang, "（エイリアスなし）", "(no aliases)");
        }
        let mut out: Vec<String> = Vec::new();
        for (k, v) in &self.cfg.aliases {
            out.push(format!("{k} = {v}"));
        }
        out.join("\n")
    }

    fn cfg_hook(&mut self, rest: &str) -> Result<String, Fail> {
        let (p, r) = take_token(rest);
        let hp = HookPoint::parse(p).ok_or(Fail::msg("err.cfg"))?;
        let cmd = r.trim();
        if cmd.is_empty() {
            return Ok(match self.cfg.hooks.iter().find(|(h, _)| *h == hp) {
                Some((_, c)) => format!("hook {}: {c}", hp.as_str()),
                None => m2(self.cfg.lang, "（未登録）", "(not set)"),
            });
        }
        if cmd == "off" {
            self.cfg.hooks.retain(|(h, _)| *h != hp);
            return Ok(m2(
                self.cfg.lang,
                &format!("フックを削除しました: {}", hp.as_str()),
                &format!("hook removed: {}", hp.as_str()),
            ));
        }
        self.cfg.hooks.retain(|(h, _)| *h != hp);
        self.cfg.hooks.push((hp, cmd.to_string()));
        Ok(m2(
            self.cfg.lang,
            &format!("フックを登録しました: {} = {cmd}", hp.as_str()),
            &format!("hook set: {} = {cmd}", hp.as_str()),
        ))
    }

    fn cfg_list(&self) -> String {
        let lang = self.cfg.lang;
        let none = m2(lang, "（なし）", "(none)");
        let mut s = String::new();
        s.push_str(&format!("color: {}\n", on_off(self.cfg.color)));
        s.push_str(&format!("lang: {}\n", self.cfg.lang.as_str()));
        s.push_str(&format!("strict: {}\n", on_off(self.cfg.strict)));
        s.push_str("aliases:\n");
        if self.cfg.aliases.is_empty() {
            s.push_str(&format!("  {none}\n"));
        } else {
            for (k, v) in &self.cfg.aliases {
                s.push_str(&format!("  {k} = {v}\n"));
            }
        }
        s.push_str("hooks:\n");
        if self.cfg.hooks.is_empty() {
            s.push_str(&format!("  {none}\n"));
        } else {
            for (h, c) in &self.cfg.hooks {
                let note = if self.hooks_allowed {
                    String::new()
                } else {
                    m2(
                        lang,
                        "（実行には --allow-hooks が必要）",
                        " (needs --allow-hooks)",
                    )
                };
                s.push_str(&format!("  {}: {c}{note}\n", h.as_str()));
            }
        }
        s
    }

    // -- rc file -----------------------------------------------------------------

    /// Apply one line of `~/.kedrc` (silently ignores errors; comments start with `#`).
    pub fn apply_rc(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let (w, rest) = take_token(line);
        match w {
            "color" | "lang" | "strict" => {
                let _ = self.cfg_set(w, rest.trim());
            }
            "alias" => {
                let (short, r) = take_token(rest);
                let full = r.trim();
                if !short.is_empty() && !full.is_empty() {
                    let _ = self.alias_set(short, full);
                }
            }
            "hook" => {
                let (p, r) = take_token(rest);
                if let Some(hp) = HookPoint::parse(p) {
                    let c = r.trim();
                    if c == "off" {
                        self.cfg.hooks.retain(|(h, _)| *h != hp);
                    } else if !c.is_empty() {
                        self.cfg.hooks.retain(|(h, _)| *h != hp);
                        self.cfg.hooks.push((hp, c.to_string()));
                    }
                }
            }
            _ => {}
        }
    }

    /// Serialize the config in `~/.kedrc` format.
    pub fn to_rc(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("color {}\n", on_off(self.cfg.color)));
        s.push_str(&format!("lang {}\n", self.cfg.lang.as_str()));
        s.push_str(&format!("strict {}\n", on_off(self.cfg.strict)));
        for (k, v) in &self.cfg.aliases {
            s.push_str(&format!("alias {k} {v}\n"));
        }
        for (h, c) in &self.cfg.hooks {
            s.push_str(&format!("hook {} {c}\n", h.as_str()));
        }
        s
    }
}

// ---------------------------------------------------------------------------
// Parsing helpers
// ---------------------------------------------------------------------------

/// Split off the first whitespace-delimited token. The remainder is returned
/// verbatim after a *single* separator character, so one extra leading space in
/// text payloads is preserved (`e 5   indented: yes` keeps the 2-space indent).
fn take_token(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    }
}

fn parse_ln(s: &str) -> Result<usize, Fail> {
    s.parse::<usize>().map_err(|_| Fail::msg("err.line"))
}

/// A line argument: a number or `$` (the last line).
enum LineSpec {
    Num(usize),
    Last,
}

fn parse_line_spec(tok: &str) -> Result<LineSpec, Fail> {
    if tok == "$" {
        return Ok(LineSpec::Last);
    }
    parse_ln(tok).map(LineSpec::Num)
}

/// Resolve a spec against the current buffer length. `allow_zero` lets `$`
/// resolve to 0 on an empty file (so `add $` can start a new file).
fn resolve_spec(spec: LineSpec, len: usize, allow_zero: bool) -> Result<usize, Fail> {
    match spec {
        LineSpec::Num(n) => Ok(n),
        LineSpec::Last => {
            if len == 0 {
                if allow_zero {
                    Ok(0)
                } else {
                    Err(Fail::msg("err.line"))
                }
            } else {
                Ok(len)
            }
        }
    }
}

/// Quote-aware tokenizer for `replace`: `"a b"` is one argument (spaces kept),
/// `""` is an empty argument, unquoted tokens behave like split_whitespace.
/// Unterminated quotes are a usage error.
fn split_args(s: &str) -> Result<Vec<String>, Fail> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut in_quote = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                in_quote = !in_quote;
                started = true;
            }
            '\\' if in_quote => match it.peek() {
                Some('"') => {
                    cur.push('"');
                    it.next();
                }
                Some('\\') => {
                    cur.push('\\');
                    it.next();
                }
                _ => cur.push('\\'),
            },
            c if !in_quote && c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            c => {
                cur.push(c);
                started = true;
            }
        }
    }
    if in_quote {
        return Err(Fail::msg("err.args"));
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

/// Parse the `find` keyword: either verbatim (multi-word allowed) or a single
/// `"quoted keyword"` with `\"` / `\\` escapes.
fn parse_quoted_keyword(s: &str) -> Result<String, Fail> {
    let after = match s.strip_prefix('"') {
        None => return Ok(s.to_string()),
        Some(after) => after,
    };
    let mut out = String::new();
    let mut chars = after.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                if !after[i + 1..].trim().is_empty() {
                    return Err(Fail::msg("err.args"));
                }
                return Ok(out);
            }
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, o)) => {
                    out.push('\\');
                    out.push(o);
                }
                None => return Err(Fail::msg("err.args")),
            },
            _ => out.push(c),
        }
    }
    Err(Fail::msg("err.args"))
}

/// `<< WORD` / `<<WORD` -> Some(WORD); no heredoc -> None; malformed -> Err.
fn parse_heredoc(rest: &str) -> Result<Option<String>, Fail> {
    match rest.trim_start().strip_prefix("<<") {
        None => Ok(None),
        Some(after) => {
            let term = after.trim();
            if term.is_empty() || term.contains(char::is_whitespace) {
                Err(Fail::msg("err.args"))
            } else {
                Ok(Some(term.to_string()))
            }
        }
    }
}

/// Expand escapes and split into lines:
/// `\n` -> newline, `\t` -> tab, `\\` -> backslash (so `\\n` stays a literal `\n`).
fn expand_newlines(s: &str) -> Vec<String> {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out.split('\n').map(|x| x.to_string()).collect()
}

// ---------------------------------------------------------------------------
// In-editor help
// ---------------------------------------------------------------------------

const HELP_JA: &str = "\
コマンド一覧（フル / 短縮）:
  view   | v   [開始] [終了]        行番号付きで表示（引数なしで全体 or 現在位置周辺。$ = 最終行）
  edit   | e   <行> <テキスト>      行を丸ごと書き換え（\"\\n\" で複数行に展開）
  edit   | e   <開始> <終了> << EOF 範囲をヒアドキュメントのブロックで丸ごと置換
  add    | a   <行> <テキスト>      行の下に挿入（0 = 先頭、$ = 末尾、\"<< EOF\" で複数行入力）
  replace| r   <行> [終了] <旧> <新> 置換。\"r 5 10 旧 新\" で範囲指定（4トークン）、
                                   \"all\" / \"*\" でファイル全体。
                                   \"空白を含む語\" は二重引用符、\"\" は空への置換（削除）
  delete | d   <行> [終了]          行削除（範囲指定可、$ = 最終行）
  find   | f   [-i] <キーワード>    検索（-i で大文字小文字を無視。\"空白を含む語\" は引用符で）
  indent | i   <行> <テキスト>      元の行のインデントを引き継いで中身だけ書き換え
  undo   | u                        直前の変更を取り消し
  redo                        取り消しをやり直し
  diff                        保存時との差分（+ / - 形式）
  config | cfg <サブ> [引数...]    list / color on|off / lang ja|en / strict on|off
                                   alias <短縮> <コマンド> / hook <save|edit> <コマンド>
  save   | s                      保存（CLI がファイルへ書き込み）
  quit   | q                      終了（未保存時は警告。'q!' で強制、'sq' で保存して終了）
  help   | h                      この一覧

テキストのエスケープ: \"\\n\" = 改行、\"\\\\n\" = 文字としての \\n、\"\\\\t\" = タブ。
ヒアドキュメント（<< EOF）の本文は行頭のインデントがそのまま保たれます。";

const HELP_EN: &str = "\
Commands (full / short):
  view   | v   [start] [end]        show lines with numbers (no args = all or window; $ = last)
  edit   | e   <line> <text>        rewrite a line (\"\\n\" expands to several lines)
  edit   | e   <start> <end> << EOF replace a range of lines with a heredoc block
  add    | a   <line> <text>        insert below (0 = top, $ = append; \"<< EOF\" heredoc)
  replace| r   <line> [end] <old> <new>
                                   replace; \"r 5 10 old new\" = range (4 tokens),
                                   \"all\" / \"*\" = whole file; \"quoted old\" allows
                                   spaces, \"\" = empty replacement (deletes text)
  delete | d   <line> [end]         delete a line or inclusive range ($ = last line)
  find   | f   [-i] <keyword>       search lines (\"quoted keyword\" may contain spaces)
  indent | i   <line> <text>        rewrite content keeping the line's indent
  undo   | u                        revert the last change
  redo                         re-apply the reverted change
  diff                         +/- diff against the last saved state
  config | cfg <sub> [args...]     list / color on|off / lang ja|en / strict on|off
                                   alias <short> <command> / hook <save|edit> <command>
  save   | s                      mark buffer saved (the CLI writes the file)
  quit   | q                      quit (warns if unsaved; 'q!' force, 'sq' save & quit)
  help   | h                      this list

Text escaping: \"\\n\" = newline, \"\\\\n\" = literal backslash-n, \"\\\\t\" = tab.
Heredoc (<< EOF) bodies keep their leading indentation untouched.";

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn en() -> Editor {
        let mut e = Editor::new();
        e.config_mut().lang = Lang::En;
        e
    }

    fn ed_with(text: &str) -> Editor {
        let mut e = en();
        e.load_str(text);
        e
    }

    #[test]
    fn add_edit_view_basics() {
        let mut e = en();
        e.execute("add 0 alpha");
        e.execute("add 1 beta");
        e.execute("add 2 gamma");
        assert_eq!(e.lines(), &["alpha", "beta", "gamma"]);
        let out = e.execute("view");
        assert!(out.contains("1: alpha") && out.contains("3: gamma"));
        let out = e.execute("v 2 3");
        assert!(out.starts_with("2: beta"));
        assert!(!out.contains("alpha"));
    }

    #[test]
    fn edit_replaces_line_and_validates() {
        let mut e = ed_with("a\nb\nc");
        e.execute("e 2 B");
        assert_eq!(e.lines(), &["a", "B", "c"]);
        assert!(e.execute("e 9 x").contains("invalid"));
        assert!(e.execute("e 0 x").contains("invalid"));
        assert!(e.execute("e x").contains("invalid"));
    }

    #[test]
    fn add_zero_top_and_boundary() {
        let mut e = ed_with("b\nc");
        e.execute("a 0 a");
        assert_eq!(e.lines()[0], "a");
        assert!(e.execute("a 9 x").contains("invalid"));
        let mut e2 = ed_with("b");
        e2.execute("a 1 x");
        assert_eq!(e2.lines(), &["b", "x"]);
    }

    #[test]
    fn delete_range_and_history() {
        let mut e = ed_with("1\n2\n3\n4\n5");
        e.execute("d 2 4");
        assert_eq!(e.lines(), &["1", "5"]);
        e.execute("u");
        assert_eq!(e.lines().len(), 5);
        e.execute("redo");
        assert_eq!(e.lines(), &["1", "5"]);
        e.execute("u");
        e.execute("u"); // undo the redo
        assert_eq!(e.lines().len(), 5);
        assert!(e.execute("u").contains("nothing to undo"));
    }

    #[test]
    fn delete_content_is_restored_by_undo() {
        let mut e = ed_with("a\nb\nc\nd");
        e.execute("d 2 3");
        assert_eq!(e.lines(), &["a", "d"]);
        e.execute("u");
        assert_eq!(e.lines(), &["a", "b", "c", "d"]);
    }

    #[test]
    fn undo_redo_empty_stacks() {
        let mut e = ed_with("x");
        assert!(e.execute("u").contains("nothing to undo"));
        assert!(e.execute("redo").contains("nothing to redo"));
    }

    #[test]
    fn replace_single_and_all() {
        let mut e = ed_with("foo bar\nbaz\nfoo foo");
        let out = e.execute("r 1 foo XY");
        assert!(out.contains("1"));
        assert_eq!(e.lines()[0], "XY bar");
        let out = e.execute("r all foo Z");
        assert!(out.contains("2"));
        assert_eq!(e.lines()[2], "Z Z");
        assert!(e.execute("r 1 nope X").contains("not found"));
        let mut e2 = ed_with("a");
        e2.execute("r * p P");
        assert_eq!(e2.lines()[0], "a");
    }

    #[test]
    fn replace_token_limit_is_enforced() {
        let mut e = ed_with("x");
        assert!(e.execute("r 1 a b c").contains("arguments"));
        assert!(e.execute("r").contains("arguments"));
    }

    #[test]
    fn newline_escape_expansion() {
        let mut e = ed_with("one");
        e.execute("e 1 a\\nb");
        assert_eq!(e.lines(), &["a", "b"]);
        let mut e2 = ed_with("x");
        e2.execute("e 1 a\\\\nb");
        assert_eq!(e2.lines()[0], "a\\nb");
    }

    #[test]
    fn add_multiline_via_escape() {
        let mut e = ed_with("a\nd");
        e.execute("a 1 b\\nc");
        assert_eq!(e.lines(), &["a", "b", "c", "d"]);
        e.execute("u");
        assert_eq!(e.lines(), &["a", "d"]);
    }

    #[test]
    fn tab_escape() {
        let mut e = ed_with("x");
        e.execute("e 1 a\\tb");
        assert_eq!(e.lines()[0], "a\tb");
    }

    #[test]
    fn text_after_single_space_is_verbatim() {
        let mut e = ed_with("x");
        e.execute("e 1   keep:  two");
        assert_eq!(e.lines()[0], "  keep:  two");
    }

    #[test]
    fn heredoc_basic_and_indentation() {
        let mut e = ed_with("head\ntail");
        assert!(e.execute("a 1 << EOF").contains("multi-line"));
        e.execute("  key: value");
        e.execute("    sub: 1");
        assert!(e.in_heredoc());
        let out = e.execute("EOF");
        assert!(!e.in_heredoc());
        assert_eq!(e.lines(), &["head", "  key: value", "    sub: 1", "tail"]);
        assert!(out.contains("inserted"));
    }

    #[test]
    fn heredoc_custom_terminator_and_empty_body() {
        let mut e = ed_with("");
        e.execute("a 0 << END");
        e.execute("x");
        e.execute("END");
        assert_eq!(e.lines(), &["x"]);
        let mut e2 = ed_with("");
        e2.execute("a 0 << EOF");
        e2.execute("EOF");
        assert_eq!(e2.lines(), &[""]);
    }

    #[test]
    fn heredoc_glued_form() {
        let mut e = ed_with("");
        e.execute("a 0 <<EOF");
        e.execute("body");
        e.execute("EOF");
        assert_eq!(e.lines(), &["body"]);
    }

    #[test]
    fn heredoc_undo_is_single_step() {
        let mut e = ed_with("a");
        e.execute("a 1 << EOF");
        e.execute("b");
        e.execute("c");
        e.execute("EOF");
        assert_eq!(e.lines().len(), 3);
        e.execute("u");
        assert_eq!(e.lines(), &["a"]);
    }

    #[test]
    fn heredoc_lines_are_content_not_commands() {
        let mut e = ed_with("");
        e.execute("a 0 << EOF");
        assert!(e.execute("view").is_empty());
        e.execute("EOF");
        assert_eq!(e.lines(), &["view"]);
    }

    #[test]
    fn heredoc_malformed_term() {
        let mut e = ed_with("x");
        assert!(e.execute("a 0 <<").contains("arguments"));
        assert!(e.execute("a 0 << A B").contains("arguments"));
        assert!(!e.in_heredoc());
    }

    #[test]
    fn edit_heredoc_replaces_block() {
        let mut e = ed_with("a\nb\nc");
        e.execute("e 2 << EOF");
        e.execute("x");
        e.execute("y");
        e.execute("EOF");
        assert_eq!(e.lines(), &["a", "x", "y", "c"]);
    }

    #[test]
    fn find_basic_and_casefold() {
        let mut e = ed_with("Timeout=5\ntimeout handler\nnothing");
        let out = e.execute("f timeout");
        assert!(out.contains("2: timeout handler"));
        assert!(!out.contains("Timeout=5"));
        let out = e.execute("f -i timeout");
        assert!(out.contains("1: Timeout=5"));
        assert!(out.contains("2: timeout handler"));
        assert!(e.execute("f zzz").contains("not found"));
        assert!(e.execute("f").contains("empty search"));
        e.config_mut().strict = true;
        assert_eq!(e.execute("f zzz"), "?");
    }

    #[test]
    fn find_keyword_may_contain_spaces() {
        let mut e = ed_with("hello world\nbye");
        let out = e.execute("f hello world");
        assert!(out.contains("1: hello world"));
    }

    #[test]
    fn diff_basic_and_reset_on_save() {
        let mut e = ed_with("a\nb\nc");
        e.execute("e 2 B");
        e.execute("a 3 d");
        let out = e.execute("diff");
        assert!(out.contains("-b"));
        assert!(out.contains("+B"));
        assert!(out.contains("+d"));
        e.execute("s");
        assert!(e.execute("diff").contains("no changes"));
    }

    #[test]
    fn diff_no_change() {
        let mut e = ed_with("a\nb");
        assert!(e.execute("diff").contains("no changes"));
    }

    #[test]
    fn diff_reports_only_changed_lines() {
        // regression (agent field report): a middle edit plus a trailing
        // append must NOT drag unchanged tail lines into the diff
        let mut e = ed_with("logging:\n  level: info\n  format: json");
        e.execute("e 2   level: debug");
        e.execute("a 3   extra: true");
        let out = e.execute("diff");
        assert!(out.contains("-  level: info"));
        assert!(out.contains("+  level: debug"));
        assert!(out.contains("+  extra: true"));
        assert!(!out.contains("-logging:"));
        assert!(!out.contains("+logging:"));
        assert!(!out.contains("-  format: json"));
        assert!(!out.contains("+  format: json"));
    }

    #[test]
    fn diff_interleaved_edits() {
        let mut e = ed_with("1\n2\n3\n4\n5");
        e.execute("e 2 nine");
        e.execute("e 4 eight");
        let out = e.execute("diff");
        assert!(out.contains("-2"));
        assert!(out.contains("+nine"));
        assert!(out.contains("-4"));
        assert!(out.contains("+eight"));
        assert!(!out.contains("-3"));
        assert!(!out.contains("+3"));
    }

    #[test]
    fn diff_precise_on_large_scattered_edits() {
        // regression (agent field report): scattered edits in a 3000-line file
        // used to exceed the old DP budget and fall back to the whole-middle
        // dump. 300 scattered edits (D = 600) stay well within the Myers cap.
        let mut original = String::new();
        let mut modified = String::new();
        for i in 1..=3000 {
            original.push_str(&format!("line{i}\n"));
            if i % 10 == 0 {
                modified.push_str(&format!("CHANGED{i}\n"));
            } else {
                modified.push_str(&format!("line{i}\n"));
            }
        }
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().filter(|l| l.starts_with('-')).count(), 300);
        assert_eq!(out.lines().filter(|l| l.starts_with('+')).count(), 300);
        assert!(out.contains("-line10"));
        assert!(out.contains("+CHANGED10"));
        assert!(out.contains("+CHANGED3000"));
        assert!(!out.contains("-line2\n"));
        assert!(!out.contains("+line2\n"));
        assert!(!out.contains("approximated"));
    }

    #[test]
    fn diff_anchored_equal_length() {
        // D = 1500 > Myers cap: the anchor fallback keeps it precise
        let mut original = String::new();
        let mut modified = String::new();
        for i in 1..=3000 {
            original.push_str(&format!("line{i}\n"));
            if i % 4 == 0 {
                modified.push_str(&format!("CHANGED{i}\n"));
            } else {
                modified.push_str(&format!("line{i}\n"));
            }
        }
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().filter(|l| l.starts_with('-')).count(), 750);
        assert_eq!(out.lines().filter(|l| l.starts_with('+')).count(), 750);
        assert!(!out.contains("approximated"));
        assert!(!out.contains("too large"));
    }

    #[test]
    fn diff_anchored_every_second_line() {
        // D = 3000 > cap, but 1500 unique unchanged lines act as anchors:
        // every edit is still reported precisely
        let mut original = String::new();
        let mut modified = String::new();
        for i in 1..=3000 {
            original.push_str(&format!("line{i}\n"));
            if i % 2 == 0 {
                modified.push_str(&format!("CHANGED{i}\n"));
            } else {
                modified.push_str(&format!("line{i}\n"));
            }
        }
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().filter(|l| l.starts_with('-')).count(), 1500);
        assert_eq!(out.lines().filter(|l| l.starts_with('+')).count(), 1500);
        assert!(!out.contains("approximated"));
        assert!(!out.contains("too large"));
    }

    #[test]
    fn diff_anchored_deletion_plus_edits() {
        // agent field report: 1 deletion + 1000 replacements in a 10k-line
        // file used to produce a misleading "everything changed" summary
        let mut original = String::new();
        for i in 1..=10001 {
            original.push_str(&format!("line{i}\n"));
        }
        let mut modified = String::new();
        for i in 1..=10001 {
            if i == 5 {
                continue; // the deletion
            }
            if i >= 10 && i % 10 == 0 {
                modified.push_str(&format!("CHANGED{i}\n")); // 1000 replacements
            } else {
                modified.push_str(&format!("line{i}\n"));
            }
        }
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().filter(|l| l.starts_with('-')).count(), 1001);
        assert_eq!(out.lines().filter(|l| l.starts_with('+')).count(), 1000);
        assert!(out.contains("-line5"));
        assert!(out.contains("-line10"));
        assert!(out.contains("+CHANGED10"));
        assert!(!out.contains("approximated"));
        assert!(!out.contains("too large"));
    }

    #[test]
    fn diff_no_anchors_vague_summary() {
        // all-duplicate lines: no anchors exist -> vague summary, no numbers
        let mut original = String::new();
        let mut modified = String::new();
        for _ in 0..3000 {
            original.push_str("x\n");
            modified.push_str("y\n");
        }
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().count(), 1);
        assert!(out.contains("too large to display precisely"));
        assert!(out.contains("at least 1000"));
    }

    #[test]
    fn diff_anchored_crude_segment_notes() {
        // a contiguous 1200-line rewrite between anchors (s0 before, e1
        // after) exceeds the Myers cap per segment: crude render + note
        let mut original = String::from("s0\n");
        let mut modified = String::from("s0\n");
        for i in 1..=1200 {
            original.push_str(&format!("u{i}\n"));
            modified.push_str(&format!("v{i}\n"));
        }
        original.push_str("e1\ntail\n");
        modified.push_str("e1\nTAIL\n");
        let mut e = ed_with(&modified);
        e.initial = original.lines().map(|l| l.to_string()).collect();
        let out = e.execute("diff");
        assert_eq!(out.lines().filter(|l| l.starts_with('-')).count(), 1201);
        assert_eq!(out.lines().filter(|l| l.starts_with('+')).count(), 1201);
        assert!(out.contains("approximated"));
        assert!(out.contains("-u1"));
        assert!(out.contains("+v1"));
        assert!(out.contains("-tail"));
        assert!(out.contains("+TAIL"));
    }

    #[test]
    fn save_quit_semantics() {
        let mut e = ed_with("x");
        e.set_path(Some("f.txt".into()));
        e.execute("e 1 y");
        assert!(e.is_dirty());
        let out = e.execute("q");
        assert!(out.contains("unsaved"));
        assert!(e.should_quit().is_none());
        let out = e.execute("q!");
        assert!(e.should_quit() == Some(true));
        assert!(out.contains("bye"));

        let mut e2 = ed_with("x");
        e2.set_path(Some("f.txt".into()));
        e2.execute("e 1 y");
        let out = e2.execute("sq");
        assert!(out.contains("saved: f.txt"));
        assert!(out.contains("bye"));
        assert!(!e2.is_dirty());
        assert!(e2.should_quit().is_some());
    }

    #[test]
    fn strict_question_mark_then_help_detail() {
        let mut e = ed_with("x");
        e.config_mut().strict = true;
        assert_eq!(e.execute("bogus 1"), "?");
        assert_eq!(e.execute("nope"), "?");
        let h = e.execute("help");
        assert!(h.contains("unknown command"));
        assert!(h.contains("view"));
        e.execute("v");
        let h2 = e.execute("help");
        assert!(!h2.contains("last error"));
    }

    #[test]
    fn alias_lifecycle() {
        let mut e = ed_with("a\nb");
        assert!(e.execute("cfg alias vv view").contains("alias set"));
        let out = e.execute("vv");
        assert!(out.contains("1: a") && out.contains("2: b"));
        assert!(e.execute("cfg alias v view").contains("invalid"));
        assert!(e.execute("cfg alias zz bogus").contains("invalid"));
        assert!(e.execute("cfg alias vv off").contains("removed"));
        assert!(e.execute("vv").contains("unknown"));
    }

    #[test]
    fn alias_override_and_show() {
        let mut e = ed_with("a");
        e.execute("cfg alias kk diff");
        e.execute("cfg alias kk undo");
        assert_eq!(e.execute("cfg alias kk"), "kk = undo");
    }

    #[test]
    fn config_switches() {
        let mut e = ed_with("x");
        assert!(e.execute("cfg color on").contains("config updated"));
        assert!(e.execute("cfg list").contains("color: on"));
        assert!(e.execute("cfg list").contains("lang: en"));
        assert!(e.execute("cfg color").contains("color: on"));
        e.execute("cfg strict on");
        assert_eq!(e.execute("zzz"), "?");
        e.execute("cfg strict off");
        assert!(e.execute("zzz").contains("unknown"));
        assert!(e.execute("cfg lang de").contains("invalid config"));
        e.execute("cfg lang ja");
        assert!(e.execute("zzz").contains("不明"));
    }

    #[test]
    fn hooks_stored_and_flagged() {
        let mut e = ed_with("x");
        e.set_hooks_allowed(false);
        e.execute("cfg hook save yamllint %f");
        e.execute("cfg hook edit reload");
        let list = e.execute("cfg list");
        assert!(list.contains("save: yamllint %f"));
        assert!(list.contains("edit: reload"));
        assert!(list.contains("--allow-hooks"));
        assert_eq!(e.hook_cmd(HookPoint::Save), Some("yamllint %f"));
        e.execute("cfg hook save off");
        assert_eq!(e.hook_cmd(HookPoint::Save), None);
    }

    #[test]
    fn rc_roundtrip() {
        let mut e = ed_with("x");
        e.apply_rc("color on");
        e.apply_rc("lang en");
        e.apply_rc("strict on");
        e.apply_rc("alias vv view");
        e.apply_rc("hook save yamllint");
        e.apply_rc("# comment");
        e.apply_rc("");
        let rc = e.to_rc();
        assert!(rc.contains("color on"));
        assert!(rc.contains("lang en"));
        assert!(rc.contains("strict on"));
        assert!(rc.contains("alias vv view"));
        assert!(rc.contains("hook save yamllint"));
        let mut e2 = Editor::new();
        for l in rc.lines() {
            e2.apply_rc(l);
        }
        assert!(e2.config().color && e2.config().strict);
        assert_eq!(e2.config().lang, Lang::En);
        assert_eq!(e2.hook_cmd(HookPoint::Save), Some("yamllint"));
        assert!(e2.execute("cfg list").contains("vv = view"));
    }

    #[test]
    fn view_window_hint_for_big_files() {
        let mut big = String::new();
        for i in 1..=100 {
            big.push_str(&format!("line{i}\n"));
        }
        let mut e = ed_with(&big);
        let out = e.execute("view");
        assert!(out.contains("showing lines 1-30 of 100"));
        assert!(out.contains("1: line1"));
        assert!(out.contains("30: line30"));
        assert!(!out.contains("31: line31"));
        let out = e.execute("view 90 100");
        assert!(out.contains("90: line90"));
        assert!(out.contains("100: line100"));
        assert!(!out.contains("showing lines"));
    }

    #[test]
    fn view_window_follows_cursor() {
        let mut big = String::new();
        for i in 1..=100 {
            big.push_str(&format!("line{i}\n"));
        }
        let mut e = ed_with(&big);
        e.execute("view 80 80");
        let out = e.execute("view");
        assert!(out.contains("80: line80"), "cursor line must be in the window: {out}");
        assert!(out.contains("showing lines"));
    }

    #[test]
    fn empty_file_view_and_ops() {
        let mut e = en();
        assert!(e.execute("v").contains("empty file"));
        assert!(e.execute("e 1 x").contains("invalid"));
        assert!(e.execute("d 1").contains("range"));
        e.execute("a 0 first");
        assert_eq!(e.lines(), &["first"]);
    }

    #[test]
    fn dirty_tracking_with_undo() {
        let mut e = ed_with("x");
        assert!(!e.is_dirty());
        e.execute("e 1 y");
        assert!(e.is_dirty());
        e.execute("u");
        assert!(!e.is_dirty());
    }

    #[test]
    fn unknown_command_non_strict_verbose() {
        let mut e = ed_with("x");
        assert!(e.execute("zzz").contains("unknown command"));
    }

    #[test]
    fn empty_input_is_silent() {
        let mut e = ed_with("x");
        assert_eq!(e.execute(""), "");
        assert_eq!(e.execute("   "), "");
    }

    #[test]
    fn load_resets_everything() {
        let mut e = ed_with("a\nb");
        e.execute("e 1 z");
        assert!(e.is_dirty());
        e.load_str("x");
        assert!(!e.is_dirty());
        assert_eq!(e.lines(), &["x"]);
        assert!(e.execute("u").contains("nothing to undo"));
    }

    #[test]
    fn color_view_emits_ansi_when_enabled() {
        let mut e = ed_with("# comment\nkey: value");
        assert!(!e.execute("v").contains('\x1b'));
        e.config_mut().color = true;
        let out = e.execute("v");
        assert!(out.contains('\x1b'));
        let d = e.execute("e 2 x");
        let _ = d;
        e.execute("e 1 x");
        assert!(e.execute("diff").contains('\x1b'));
    }

    #[test]
    fn events_are_emitted_and_capped() {
        let mut e = ed_with("a");
        e.execute("e 1 b");
        e.execute("s");
        let evs = e.take_events();
        assert!(evs.contains(&Event::Edited));
        assert!(evs.contains(&Event::Saved));
        assert!(e.take_events().is_empty());
    }

    #[test]
    fn help_lists_commands_in_both_langs() {
        let mut e = en();
        assert!(e.execute("help").contains("find"));
        e.execute("cfg lang ja");
        assert!(e.execute("h").contains("検索"));
    }

    // -- v0.3.0 additions ----------------------------------------------------

    #[test]
    fn quoted_replace_with_spaces_and_empty() {
        let mut e = ed_with("hello world\nplain");
        e.execute("r 1 \"hello world\" \"goodbye world\"");
        assert_eq!(e.lines()[0], "goodbye world");

        // quoted empty new = delete the text
        let mut e2 = ed_with("key: 不要な文字value");
        e2.execute("r 1 \"不要な文字\" \"\"");
        assert_eq!(e2.lines()[0], "key: value");

        // unquoted 2-token form still deletes
        let mut e3 = ed_with("aXXb");
        e3.execute("r 1 XX");
        assert_eq!(e3.lines()[0], "ab");

        assert!(e.execute("r 1 \"\" x").contains("arguments"));
        assert!(e.execute("r 1 \"unterminated").contains("arguments"));

        // quoted old with 2 tokens = empty replacement (delete)
        let mut e4 = ed_with("a b c");
        assert!(e4.execute("r 1 \"a b\"").contains("replaced"));
        assert_eq!(e4.lines()[0], " c");
    }

    #[test]
    fn range_replace() {
        let mut e = ed_with("a\nold\nold\nold\nz");
        e.execute("r 2 4 old new");
        assert_eq!(e.lines(), &["a", "new", "new", "new", "z"]);

        let mut e2 = ed_with("x\nold\nold");
        assert!(e2.execute("r 2 3 nope new").contains("not found"));
        e2.execute("r 2 $ old new");
        assert_eq!(e2.lines(), &["x", "new", "new"]);

        // quoted new with spaces inside a range
        let mut e3 = ed_with("1\nv old v\n2");
        e3.execute("r 2 2 old \"A B\"");
        assert_eq!(e3.lines()[1], "v A B v");
    }

    #[test]
    fn dollar_is_last_line() {
        let mut e = ed_with("a\nb\nc");
        assert!(e.execute("view $").contains("3: c"));
        let out = e.execute("v 1 $");
        assert!(out.contains("1: a") && out.contains("3: c"));
        e.execute("add $ d");
        assert_eq!(e.lines(), &["a", "b", "c", "d"]);
        e.execute("e $ D");
        assert_eq!(e.lines()[3], "D");
        e.execute("d $");
        assert_eq!(e.lines(), &["a", "b", "c"]);
        e.execute("r $ c C");
        assert_eq!(e.lines()[2], "C");

        // on an empty file, `add $` starts the file; `view $` / `i $` are errors
        let mut e2 = en();
        assert!(e2.execute("view $").contains("invalid"));
        assert!(e2.execute("i $ x").contains("invalid"));
        e2.execute("add $ first");
        assert_eq!(e2.lines(), &["first"]);
    }

    #[test]
    fn edit_range_heredoc() {
        let mut e = ed_with("1\n2\n3\n4\n5\n6");
        e.execute("e 2 4 << EOF");
        e.execute("x");
        e.execute("y");
        e.execute("EOF");
        assert_eq!(e.lines(), &["1", "x", "y", "5", "6"]);
        e.execute("u");
        assert_eq!(e.lines(), &["1", "2", "3", "4", "5", "6"]);
        e.execute("redo");
        assert_eq!(e.lines(), &["1", "x", "y", "5", "6"]);

        // empty body deletes the range
        let mut e2 = ed_with("1\n2\n3\n4");
        e2.execute("e 2 3 << EOF");
        e2.execute("EOF");
        assert_eq!(e2.lines(), &["1", "4"]);

        // inline text is verbatim even when it starts with a digit
        let mut e3 = ed_with("t");
        e3.execute("e 1 10分後");
        assert_eq!(e3.lines()[0], "10分後");
    }

    #[test]
    fn indent_command() {
        let mut e = ed_with("server:\n  port: 8080");
        e.execute("i 1 listen: true");
        assert_eq!(e.lines()[0], "listen: true"); // no indent to inherit
        e.execute("i 2 timeout: 30");
        assert_eq!(e.lines()[1], "  timeout: 30"); // inherits 2-space indent

        // multi-line text keeps its relative indentation on top of the base indent
        let mut e2 = ed_with("  block:");
        e2.execute("i 1 a:\n  b: 1");
        assert_eq!(e2.lines(), &["  a:", "    b: 1"]);
        e2.execute("u");
        assert_eq!(e2.lines(), &["  block:"]);

        // heredoc variant
        e2.execute("i 1 << EOF");
        e2.execute("key: value");
        e2.execute("EOF");
        assert_eq!(e2.lines()[0], "  key: value");

        // missing text is an error
        let mut e3 = ed_with("x");
        assert!(e3.execute("i 1").contains("arguments"));
    }

    #[test]
    fn find_quoted_keyword() {
        let mut e = ed_with("max players = 10\nmin players = 2\nx");
        let out = e.execute("f \"max players\"");
        assert!(out.contains("1: max players = 10"));
        assert!(!out.contains("min"));
        // escaped quotes inside the keyword
        let mut e2 = ed_with("say \"hi\" now\nnothing");
        let out = e2.execute("f \"say \\\"hi\\\"\"");
        assert!(out.contains("1: say \"hi\" now"));
    }

    #[test]
    fn new_file_workflow_in_core() {
        let mut e = en(); // no load_str: fresh file
        assert!(e.execute("v").contains("empty file"));
        e.execute("add $ first");
        e.execute("a $ second");
        assert_eq!(e.lines(), &["first", "second"]);
        assert!(e.is_dirty());
    }

    #[test]
    fn crlf_roundtrip() {
        let mut e = Editor::new();
        e.load_str("a\r\nb\r\n");
        assert!(e.uses_crlf());
        e.execute("e 2 B");
        assert_eq!(e.content(), "a\r\nB\r\n");
        assert!(e.is_dirty());
    }

    #[test]
    fn lf_files_stay_lf() {
        let mut e = ed_with("a\nb\n");
        assert!(!e.uses_crlf());
        e.execute("a 1 x");
        assert_eq!(e.content(), "a\nx\nb\n");
    }

    #[test]
    fn mixed_endings_prefer_crlf() {
        let mut e = Editor::new();
        e.load_str("a\r\nb\n");
        assert!(e.uses_crlf());
        assert_eq!(e.content(), "a\r\nb\r\n");
    }

    #[test]
    fn empty_file_gains_trailing_newline() {
        // an existing 0-byte file: writing content must end with a newline
        let mut e = Editor::new();
        e.load_str("");
        assert!(e.has_trailing_newline());
        e.execute("a $ hello");
        assert_eq!(e.content(), "hello\n");
        // a brand-new (never loaded) buffer too
        let mut e2 = en();
        e2.execute("add $ hello");
        assert_eq!(e2.content(), "hello\n");
    }

    #[test]
    fn trailing_newline_preserved() {
        let mut e = Editor::new();
        e.load_str("a\nb");
        assert!(!e.has_trailing_newline());
        e.execute("a 1 x");
        assert_eq!(e.content(), "a\nx\nb");
        let mut e2 = ed_with("a\nb\n");
        e2.execute("a 1 x");
        assert_eq!(e2.content(), "a\nx\nb\n");
    }

    #[test]
    fn tea_easter_egg() {
        let mut e = ed_with("x");
        let out = e.execute("tea");
        assert!(out.contains("418"));
        assert!(out.contains("teapot"));
        assert!(out.contains("HTCPCP"));
        // the egg is not an error: it answers fully even in strict mode
        e.config_mut().strict = true;
        assert!(e.execute("tea").contains("418"));
        assert_eq!(e.execute("zzz"), "?");
    }
}
