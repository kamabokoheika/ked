//! CLI-facing help texts: `--help`, `--ai-help`, `--version` and the interactive banner.
//! Presentation layer only; command behavior lives in `core.rs`.

use ked::core::{Lang, VERSION};

const BAR: &str = "============================================================";

pub fn version_text(lang: Lang) -> String {
    match lang {
        Lang::Ja => format!(
            "ked v{VERSION}\nKamaboko Editor (ked) — 超軽量・依存ゼロ・ピュアテキスト行エディタ\n\
             102% AI 生成 / 102% AI-generated\n\
             Copyright (c) 2026 kamabokoheika — License: MIT\n\
             https://github.com/kamabokoheika/ked\n"
        ),
        Lang::En => format!(
            "ked v{VERSION}\nKamaboko Editor (ked) — ultra-light, zero-dependency, pure-text line editor\n\
             102% AI-generated\n\
             Copyright (c) 2026 kamabokoheika — License: MIT\n\
             https://github.com/kamabokoheika/ked\n"
        ),
    }
}

pub fn banner(lang: Lang) -> String {
    match lang {
        Lang::Ja => format!("ked v{VERSION} — 'help' でコマンド一覧"),
        Lang::En => format!("ked v{VERSION} — type 'help' for commands"),
    }
}

pub fn cli_help(lang: Lang) -> String {
    let head = format!("ked v{VERSION} — Kamaboko Editor\n{BAR}\n\n");
    head + if lang == Lang::Ja { HELP_CLI_JA } else { HELP_CLI_EN }
}

pub fn ai_help(lang: Lang) -> String {
    let head = format!(
        "ked (Kamaboko Editor) v{VERSION} — AI/AGENT INTEGRATION SPEC\n{BAR}\n\n"
    );
    head + if lang == Lang::Ja { HELP_AI_JA } else { HELP_AI_EN }
}

const HELP_CLI_EN: &str = r##"USAGE:
  ked [options] [file]

OPTIONS:
  -h, --help         show this help and exit
      --ai-help      show the dense machine-readable spec for AI agents / LLMs
  -v, --version      show version and credits
      --color        enable ANSI coloring (off by default)
      --no-color     force coloring off
      --lang ja|en   UI language (default: ja)
      --strict       errors answer with a bare "?"
      --allow-hooks  permit user-defined shell hooks (config hook) to run

COMMAND CHEAT SHEET (full / short):
  view    | v   [start] [end]        show lines with numbers
  edit    | e   <line> <text>        rewrite a line ("\n" = multi-line)
  add     | a   <line> <text>        insert below (0 = top; "<< EOF" = heredoc)
  replace | r   <line> <old> <new>   replace in a line ("all"/"*" = whole file)
  delete  | d   <line> [end]         delete a line or range
  find    | f   [-i] <keyword>       search lines
  undo    | u   / redo               history
  diff                               +/- diff vs saved state
  config  | cfg list|color|lang|strict|alias|hook
  save    | s   / quit / q / q! / sq
  help    | h

EXAMPLES:
  echo -e "e 2 hello\nsq" | ked memo.txt      # edit line 2, save & quit
  printf 'f -i timeout\nq\n' | ked s.conf     # case-insensitive search
"##;

const HELP_CLI_JA: &str = r##"使い方:
  ked [オプション] [ファイル]

起動オプション:
  -h, --help         このヘルプを表示して終了
      --ai-help      AIエージェント（LLM）向けの機械可読な仕様書を表示して終了
  -v, --version      バージョン情報を表示して終了
      --color        ANSIカラーを有効化（既定はオフ）
      --no-color     カラーを強制オフ
      --lang ja|en   表示言語（既定: ja）
      --strict       エラー時に「?」のみを返す
      --allow-hooks  config hook のシェルコマンド実行を許可

コマンドチートシート（フル / 短縮）:
  view    | v   [開始] [終了]        行番号付きで表示
  edit    | e   <行> <テキスト>      行を丸ごと書き換え（"\n" で複数行）
  add     | a   <行> <テキスト>      行の下に挿入（0 = 先頭、"<< EOF" で複数行入力）
  replace | r   <行> <旧> <新>       行内置換（"all"/"*" でファイル全体）
  delete  | d   <行> [終了]          行削除（範囲指定可）
  find    | f   [-i] <キーワード>    検索
  undo    | u   / redo               履歴操作
  diff                               保存時との差分（+ / - 形式）
  config  | cfg list|color|lang|strict|alias|hook
  save    | s   / quit / q / q! / sq
  help    | h

例:
  echo -e "e 2 hello\nsq" | ked memo.txt      # 2行目を編集して保存・終了
  printf 'f -i timeout\nq\n' | ked s.conf     # 大文字小文字を無視して検索
"##;

const HELP_AI_EN: &str = r##"WHAT IT IS
  ked is an ultra-light, ZERO-dependency, PURE-TEXT line editor.
  It performs no terminal control (no curses, no ANSI by default): every
  interaction is plain-text commands in -> plain-text results out.
  Ideal for AI agents, game-server chat consoles, low-bandwidth SSH and WASM hosts.

INVOCATION
  ked <file>                    open file, REPL on stdin/stdout (pipe-friendly)
  ked <file> --lang en|ja       UI language (default: ja)
  ked <file> --strict           error output is a bare "?"
  ked <file> --color            ANSI coloring of output
  ked <file> --allow-hooks      permit shell hooks (config hook) to run
  echo -e "v\nsq" | ked f.txt   non-interactive pipe mode

I/O CONTRACT
  - One command per stdin line. Response is plain text, possibly multi-line.
  - Empty response = accepted, nothing to report (e.g. heredoc body lines).
  - Lines are 1-BASED. Commands are space-separated tokens, full and short forms.
  - "$" refers to the LAST line in every line argument (view/edit/add/replace/
    delete/indent); on an empty file `add $` starts the file.
  - A text payload is taken VERBATIM after a single separating space, so one
    extra leading space survives: "e 5   key: value" writes "  key: value"
    (2-space indent preserved). Use heredocs for fully whitespace-critical text.
  - In replace/find, wrap an argument in double quotes to include spaces:
    r 3 "hello world" "goodbye world" — and "" means the empty string, so
    r 3 "unwanted text" "" deletes that text.
  - ked only edits UTF-8 text: non-UTF-8 files are refused at open time
    instead of being silently rewritten. The line-ending style detected at
    load (LF / CRLF) and the presence of a trailing newline are preserved
    when saving (an empty buffer gains a trailing newline).
  - Exit codes: 0 normal, 2 usage error.

COMMANDS  (full | short — syntax)
  view    | v   [start] [end]        show "line: text" rows; no args = whole file,
                                     or a ~30-line window around the cursor for
                                     files over 40 lines (a hint line is appended);
                                     $ = last line ("view 1 $")
  edit    | e   <line> <text>        rewrite the line; "\n" expands to several lines
  edit    | e   <start> <end> << [WORD]
                                     replace the whole range of lines with a
                                     heredoc block (empty block = delete the range)
  add     | a   <line> <text>        insert BELOW <line> (0 = top, $ = append);
                                     "\n" allowed
  add     | a   <line> << [WORD]     heredoc: subsequent stdin lines are inserted
                                     until a lone "EOF" (or WORD) line; body keeps
                                     its leading indentation and needs no escaping
  edit    | e   <line> << [WORD]     heredoc variant: REPLACE the line with the block
  replace | r   <line> [end] <old> <new>
                                     replace all occurrences within one line;
                                     "r 5 10 old new" limits the range to lines
                                     5-10 (4 tokens); "all"/"*" = whole file;
                                     "quoted args" may contain spaces, "" = empty
  delete  | d   <line> [end]         delete one line or an inclusive range ($ ok)
  find    | f   [-i] <keyword>       list every matching line as "line: text";
                                     -i = case-insensitive; keyword may contain
                                     spaces, either verbatim or "quoted"
  indent  | i   <line> <text>        rewrite the content while INHERITING the
                                     line's leading whitespace (indent-free YAML
                                     editing); relative extra indentation typed
                                     in the text is kept; heredoc supported
  undo    | u                        revert the last change (one heredoc = one step)
  redo                         re-apply the reverted change
  diff                         +/- diff against the last saved state
  config | cfg <sub> [args...]     see CONFIG below
  save   | s                       mark buffer saved (host writes the file)
  quit   | q                       quit; WARNS if there are unsaved changes
  q! / quit!                      force quit discarding changes
  sq                              save + quit
  help | h                        command list; right after a strict-mode "?"
                                  it also reveals the last suppressed error
  tea                             easter egg: HTCPCP 418 I'm a teapot (RFC 2324)

TEXT & ESCAPING
  "\n"   -> newline  (multi-line insert/replace from a single command line)
  "\\n"  -> literal backslash-n
  "\\t"  -> tab
  Heredoc bodies: no escaping needed, indentation preserved.
  replace takes single-token <old>/<new>; use edit/add for spaces.

CONFIG  (config | cfg <sub> [args])
  list                  show current settings
  color on|off          ANSI coloring of line numbers / comments / keys
  lang  ja|en           UI language, switches immediately
  strict on|off         on: any error answers just "?"
  alias <short> <cmd>   personal short form, e.g. "cfg alias ll view";
                        remove with "cfg alias <short> off"
  hook  <save|edit> <shell-command>
                        auto-run a command after save/edit (e.g. YAML lint or
                        server reload). Only runs when ked was started with
                        --allow-hooks, otherwise it is ignored.
  Settings persist in ~/.kedrc (memory-only in WASM builds).

ERROR BEHAVIOR
  strict off: a localized human-readable error message is printed.
  strict on:  the output is exactly "?" for ANY failure, including "not found"
              results from find/replace. Call "help" right after to read the
              details of the last suppressed error. A successful command clears it.

RECOMMENDED WORKFLOW FOR AGENTS (fewest mistakes, highest efficiency)
  1. view              see the file with authoritative line numbers
  2. find <keyword>    locate target lines fast (use -i when unsure of case)
  3. edit / indent / add << EOF
                       apply changes; batch multi-line blocks via heredoc;
                       use indent for indented lines (YAML), r 5 10 for ranges
  4. diff              verify exactly what changed before saving
  5. undo / redo       step back if something is off
  6. sq                save and quit
  Rules of thumb: one command per line; never guess line numbers — view or
  find first; prefer one precise edit over re-writing whole files; always diff
  once after a batch of edits, then sq.

PIPE EXAMPLES
  # rewrite a line and save
  printf 'e 3 enabled=true\nsq\n' | ked config.yml

  # append a multi-line block after the last line of a 12-line file
  printf 'a 12 << EOF\nlogging:\n  level: debug\nEOF\nsq\n' | ked app.yml

  # replace a phrase containing spaces, and wipe another one entirely
  printf 'r 1 "max players" "player limit"\nr all "deprecated option" ""\nsq\n' | ked server.properties

  # replace only lines 5-10 of a section, then review
  printf 'r 5 10 http2 off\ndiff\nsq\n' | ked nginx.conf

  # case-insensitive search, then quit without saving
  printf 'f -i timeout\nq\n' | ked server.properties

  # bulk replace across the file, review the diff, then save
  printf 'r all 8080 9090\ndiff\nsq\n' | ked conf.ini

WASM / EMBEDDING (Java, JavaScript, game servers)
  Build: cargo build --release --target wasm32-unknown-unknown
  Linear-memory FFI exports:
    ked_alloc(len) -> ptr            host allocates a buffer for the command
    ked_command(ptr, len) -> n       run one command; returns output byte length
    ked_output_ptr() -> ptr          read the n output bytes here
    ked_load(ptr, len)               set initial file content (UTF-8)
    ked_save_len() -> n, ked_save_ptr() -> ptr   current buffer (UTF-8)
    ked_dirty() -> 0|1               unsaved changes?
    ked_new()                        reset to an empty editor
    ked_free(ptr, len)               free buffers from ked_alloc
    ked_version_ptr/len              version string
  Protocol is identical to the pipe protocol: one command per ked_command call.
"##;

const HELP_AI_JA: &str = r##"【ked とは】
  ked は超軽量・依存クレートゼロ・純粋テキストの行エディタです。
  カーソル制御や画面クリア（curses 等）を一切使わず、コマンド（標準入力）→
  結果（標準出力）の平文テキストだけで完結します。AIエージェントのツール実行、
  ゲームサーバーのチャット経由操作、低速 SSH、Wasm ホストに最適です。

【起動方法】
  ked <file>                    ファイルを開き stdin/stdout で対話（パイプ可）
  ked <file> --lang en|ja       表示言語（既定: ja）
  ked <file> --strict           エラー出力が「?」のみになる
  ked <file> --color            ANSIカラー有効化
  ked <file> --allow-hooks      config hook のシェル実行を許可
  echo -e "v\nsq" | ked f.txt   非対話（パイプ）実行

【入出力の規約】
  - 1行に1コマンド。応答は平文テキスト（複数行のこともある）。
  - 空応答 = 受け付けたが表示すべきものなし（ヒアドキュメント本文など）。
  - 行番号は 1 始まり。コマンドは空白区切りのトークンで、フルスペルと短縮形の両対応。
  - "$" はすべての行指定（view/edit/add/replace/delete/indent）で「最終行」を
    意味する。空ファイルでは "add $" で書き始められる。
  - テキスト本文は「区切りの空白1つ」の後はそのまま（verbatim）取り込まれる。
    例: "e 5   key: value" は "  key: value"（2スペースのインデント）を書き込む。
    インデントが重要なテキストはヒアドキュメントを使うと確実。
  - replace / find では引数を二重引用符で囲むと空白を含められる:
    r 3 "hello world" "goodbye world"。また "" は空文字列を意味し、
    r 3 "不要な文字" "" でその文字列だけを削除できる。
  - ked が扱うのは UTF-8 テキストのみ。UTF-8 でないファイル（Shift_JIS 等）は
    開く時点でエラーになり、黙って書き換わることはない。
    改行コード（LF / CRLF）と末尾の改行の有無は読み込み時に検出し、
    保存時もそのまま維持する（ただし空のバッファには改行を付ける）。
  - 終了コード: 0 = 正常、2 = 使い方エラー。

【コマンド一覧】（フル | 短縮 — 構文）
  view    | v   [開始] [終了]        "行番号: 内容" で表示。引数なしなら全体
                                     （40行超のファイルはカーソル周辺約30行 + ヒント行）。
                                     $ = 最終行（"view 1 $"）
  edit    | e   <行> <テキスト>      行を丸ごと書き換え。"\n" で複数行に展開
  edit    | e   <開始> <終了> << [終端語]
                                     指定範囲を行ブロックで丸ごと置換
                                     （空ブロック = 範囲の削除）
  add     | a   <行> <テキスト>      <行> の下に挿入（0 = 先頭、$ = 末尾）。"\n" 可
  add     | a   <行> << [終端語]     ヒアドキュメント: 単独行の "EOF"（または終端語）
                                     が来るまでの全行を一括挿入。行頭インデント保持、
                                     エスケープ不要。パイプ入力でも動作
  edit    | e   <行> << [終端語]     ヒアドキュメント版 edit: 行をブロックで置換
  replace | r   <行> [終了] <旧> <新>
                                     行内の全該当を置換。"r 5 10 旧 新" で 5〜10行目
                                     だけを対象（4トークン）。"all"/"*" はファイル全体。
                                     "引用符付きの語" は空白を含められ、"" は空を意味
  delete  | d   <行> [終了]          1行または範囲（両端含む）を削除（$ 可）
  find    | f   [-i] <キーワード>    一致行をすべて "行番号: 内容" で一覧。
                                     -i で大文字小文字を無視。キーワードは空白含む可
                                     （そのままでも "引用符" でも）
  indent  | i   <行> <テキスト>      元の行の行頭インデントを引き継いで中身だけ書き換え
                                     （YAML のインデント数え仕事を解消）。テキスト側の
                                     相対インデントも保持。ヒアドキュメント可
  undo    | u                        直前の変更を取り消し（ヒアドキュメント1塊=1ステップ）
  redo                         取り消しをやり直し
  diff                         保存時の状態との差分（+ / - 形式）
  config | cfg <サブ> [引数...]    下記【設定】参照
  save   | s                       保存（CLI がファイルへ書き込む）
  quit   | q                       終了（未保存の変更があれば警告）
  q! / quit!                      変更を破棄して強制終了
  sq                              保存して終了
  help | h                        コマンド一覧。strict モードで「?」が出た直後に
                                  呼ぶと、直前に抑制されたエラーの詳細を表示する
  tea                             イースターエッグ: HTCPCP 418 I'm a teapot（RFC 2324）

【テキストとエスケープ】
  "\n"   → 改行（1コマンドで複数行の一括挿入・置換が可能）
  "\\n"  → 文字としての "\n"（リテラル）
  "\\t"  → タブ
  ヒアドキュメント本文: エスケープ不要、インデント保持。
  replace の <旧>/<新> は単一トークンのみ。空白を含む置換は edit/add を使う。

【設定】（config | cfg <サブ> [引数]）
  list                  現在の設定を表示
  color on|off          行番号・コメント・キーへのANSI色付け
  lang  ja|en           表示言語（リアルタイム切り替え）
  strict on|off         on: あらゆるエラーに「?」のみ返す
  alias <短縮> <コマンド>  独自エイリアス登録（例: "cfg alias ll view"）。
                        "cfg alias <短縮> off" で削除
  hook  <save|edit> <シェルコマンド>
                        保存・編集後にコマンドを自動実行（YAML構文チェック等）。
                        ked 起動時に --allow-hooks がない場合は実行されない
  設定は ~/.kedrc に保存・復元される（Wasm ではメモリ内のみ）。

【エラー時の挙動】
  strict off: ローカライズされた人間可読なエラーメッセージを出力。
  strict on:  find/replace の「見つからない」を含むあらゆる失敗に対し、
              出力はちょうど「?」のみ。直後に "help" を呼ぶと詳細が読める。
              成功したコマンドでエラー状態はクリアされる。

【AIエージェントへの推奨手順（最もミスがなく効率的）】
  1. view              行番号付きでファイルを確認（行番号は必ずここから得る）
  2. find <キーワード> 目的の行を素早く特定（大文字小文字が不確かなら -i）
  3. edit / indent / add << EOF
                       変更を適用。複数行の塊はヒアドキュメントで一括投入。
                       インデント行（YAML）は indent、範囲は r 5 10 を活用
  4. diff              保存前に変更内容を正確に検証
  5. undo / redo       おかしければ1ステップ戻す
  6. sq                保存して終了
  原則: 1行に1コマンド。行番号を推測しない（必ず view / find で確認）。
  編集は細かく正確に。複数編集の後に diff を1回、その後 sq。

【パイプ実行例】
  # 3行目を書き換えて保存
  printf 'e 3 enabled=true\nsq\n' | ked config.yml

  # 12行のファイル末尾に複数行ブロックを追加
  printf 'a 12 << EOF\nlogging:\n  level: debug\nEOF\nsq\n' | ked app.yml

  # 空白を含む語の置換と、特定の語だけの削除
  printf 'r 1 "max players" "player limit"\nr all "非推奨オプション" ""\nsq\n' | ked server.properties

  # 5〜10行目（セクション内）だけを置換して確認
  printf 'r 5 10 http2 off\ndiff\nsq\n' | ked nginx.conf

  # 大文字小文字を無視して検索し、保存せず終了
  printf 'f -i timeout\nq\n' | ked server.properties

  # ファイル全体を一括置換し、diff で確認してから保存
  printf 'r all 8080 9090\ndiff\nsq\n' | ked conf.ini

【Wasm / 組み込み（Java, JavaScript, ゲームサーバー）】
  ビルド: cargo build --release --target wasm32-unknown-unknown
  公開される FFI（リニアメモリ経由の文字列受け渡し）:
    ked_alloc(len) -> ptr            コマンド用バッファを確保
    ked_command(ptr, len) -> n       1コマンド実行、出力バイト長を返す
    ked_output_ptr() -> ptr          出力 n バイトの読み出し位置
    ked_load(ptr, len)               初期内容を設定（UTF-8）
    ked_save_len() -> n, ked_save_ptr() -> ptr   現在のバッファ（UTF-8）
    ked_dirty() -> 0|1               未保存の変更の有無
    ked_new()                        空の状態にリセット
    ked_free(ptr, len)               ked_alloc のバッファを解放
    ked_version_ptr/len              バージョン文字列
  プロトコルはパイプと同一: ked_command 1呼び出し = 1コマンド。
"##;
