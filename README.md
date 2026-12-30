<div align="center">

# ked — Kamaboko Editor

**超軽量・依存ゼロ・ピュアテキストの行エディタ。**
An ultra-light, zero-dependency, pure-text line editor — for humans *and* AI agents.

[![release](https://github.com/kamabokoheika/ked/actions/workflows/release.yml/badge.svg)](https://github.com/kamabokoheika/ked/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![dependencies](https://img.shields.io/badge/dependencies-0-brightgreen)
![rust](https://img.shields.io/badge/rust-1.70%2B-orange)
![AI generated](https://img.shields.io/badge/AI%20generated-102%25-purple)

1バイナリ / 最小約145 KB / `std` のみ / ncurses 不要 — **平文の入出力だけで完結する**ので、
AIエージェントのツール実行・ゲーム内チャット・低速 SSH・Wasm でも崩れません。

</div>

> [!IMPORTANT]
> **このプロジェクトは AI によって 102% 作成されています。**
> （コード・テスト・ドキュメント・CI 設定・この README を含むすべてです。）
> **AI が作ったプロジェクトを使いたくない方は、本リポジトリの利用を非推奨とします。**
>
> - 開発の方針決定・動作確認は人間のオーナーが行っていますが、コードを書いているのは AI です
> - 65 件の自動テスト（`cargo test`）を用意していますが、**無保証**です。本番運用の前にご自身の環境で確認してください
> - ライセンス: [MIT](LICENSE)
> - Issue / PR は歓迎しますが、対応も AI が行うことがあります

---

## 目次

- [デモ](#デモ)
- [特徴](#特徴)
- [インストール](#インストール)
- [クイックスタート](#クイックスタート)
- [コマンドリファレンス](#コマンドリファレンス)
- [検索・置換の詳細](#検索置換の詳細)
- [複数行入力](#複数行入力)
- [設定（~/.kedrc）](#設定kedrc)
- [フック](#フック)
- [AI エージェント統合](#ai-エージェント統合)
- [Wasm / Java からの利用](#wasm--java-からの利用)
- [パフォーマンス](#パフォーマンス)
- [設計思想](#設計思想)
- [ライセンス](#ライセンス)

## デモ

```console
$ printf 'f port\ne 4   debug: false\ndiff\nsq\n' | ked server.properties
3:   port: 8080
行を書き換えました: 4 行目（1 行）
-  debug: true
+  debug: false
保存しました: server.properties
終了します。
```

`--lang en` なら英語表示になります。カーソル移動も画面クリアも一切ないため、
パイプ・SSH・チャット_bot からそのまま叩けます。

<details>
<summary>同じセッションの英語出力（クリックで展開）</summary>

```console
$ printf 'f port\ne 4   debug: false\ndiff\nsq\n' | ked server.properties --lang en
3:   port: 8080
rewrote line 4 (1 line(s))
-  debug: true
+  debug: false
saved: server.properties
bye.
```

</details>

## 特徴

- **依存クレートゼロ** — `Cargo.toml` の `[dependencies]` は空。Rust 標準ライブラリだけ
- **画面制御の完全排除** — ncurses / ANSI 制御なし（`--color` 時のみ最小限の色付け）。平文 I/O で完結
- **コアと I/O の完全分離** — 編集エンジンは `Editor::execute(&str) -> String` の純粋関数型インターフェース。ファイルシステム・stdio には触れない
- **フルスペル＋短縮形の両対応** — `view`/`v`、`replace`/`r` … 人間にも AI にも優しい
- **undo / redo / diff** — ヒアドキュメント1塊 = 1ステップで履歴管理、保存時との差分表示（変更行だけを精密に報告）
- **ファイルを黙って壊さない** — UTF-8 以外のファイルは開く時点で拒否。改行コード（LF/CRLF）は読み込み時に記憶し、保存時も維持
- **日本語 / 英語 UI** — `config lang` または `--lang` でリアルタイム切替
- **strict モード** — 本家 `ed` リスペクト。エラーは沈黙の `?` のみ（`help` で直前のエラー詳細を復元）
- **マルチターゲット** — Linux (musl 静的リンク) / Windows / macOS / Android Termux / `wasm32-unknown-unknown`

## インストール

### ワンライナー導入（Linux / macOS / Termux）

新しい VPS や Docker コンテナでも、この1行のコピペだけで使える状態になります:

```bash
curl -fsSL https://raw.githubusercontent.com/kamabokoheika/ked/main/install.sh | sh
```

中身を確認してから実行したい場合はこちら:

```bash
curl -fsSL https://raw.githubusercontent.com/kamabokoheika/ked/main/install.sh -o install.sh && sh install.sh
```

- OS とアーキテクチャ（x86_64 / aarch64）を自動判別し、最新リリースの**静的リンク**バイナリを `/usr/local/bin`（Termux は `$PREFIX/bin`）へ配置します
- 書き込み権限がない場合は `sudo` 経由、それも不可なら `~/.local/bin` へ fall back（`KED_INSTALL_DIR=~/bin sh install.sh` で明示指定可）
- 依存は `curl` または `wget` と `tar` のみ（Docker の slim イメージでもそのまま動きます）
- Windows は [Releases](../../releases) の zip を利用してください

### リリース済みバイナリ（推奨）

[Releases](../../releases) から各プラットフォームのシングルバイナリをダウンロード:

| 成果物 | 用途 |
|---|---|
| `ked-*-linux-x86_64-musl.tar.gz` | Linux（完全静的リンク） |
| `ked-*-linux-aarch64-musl.tar.gz` | Linux ARM64（Raspberry Pi 等） |
| `ked-*-windows-x86_64.zip` | Windows |
| `ked-*-macos-*.tar.gz` | macOS (Apple Silicon / Intel) |
| `ked-*-android-aarch64.tar.gz` | Android（Termux） |
| `ked-*-wasm32.wasm` | JS / Java ホスト向け Wasm |

### ソースからビルド

```bash
git clone https://github.com/kamabokoheika/ked
cd ked
cargo install --path .   # または cargo build --release
```

### Termux (Android)

```bash
curl -fsSL https://raw.githubusercontent.com/kamabokoheika/ked/main/install.sh | sh
# またはソースから: pkg install rust && cargo install --git https://github.com/kamabokoheika/ked
```

## クイックスタート

```bash
ked memo.txt                 # 対話モード（プロンプト: ked> / ヒアドキュメント中: ...> ）
ked memo.txt --lang en       # 英語 UI
ked memo.txt --strict        # エラーを「?」のみで返す
ked memo.txt --color         # 行番号・コメント・キーに簡易 ANSI カラー
ked memo.txt --allow-hooks   # config hook のシェル実行を許可
```

存在しないファイルを指定してもエラーにならず、0行の状態から書き始められます:

```console
$ printf 'view\nadd $ first\nsq\n' | ked new.yml
```

## コマンドリファレンス

| コマンド | 短縮 | 構文 | 説明 |
|---|---|---|---|
| `view` | `v` | `view [start] [end]` | 行番号付き表示（引数なしなら全体またはカーソル周辺。`$` = 最終行） |
| `edit` | `e` | `edit <line> <text>` | 行を丸ごと書き換え。`\n` で複数行展開 |
| `edit` | `e` | `edit <start> <end> << EOF` | 範囲を複数行ブロックで丸ごと置換 |
| `add` | `a` | `add <line> <text>` | 行の下に挿入（`0` で先頭、`$` で末尾） |
| `replace` | `r` | `replace <line> [end] <old> <new>` | 行内置換。`r 5 10 old new` で範囲、`all`/`*` で全体 |
| `delete` | `d` | `delete <line> [end]` | 行削除・範囲削除 |
| `find` | `f` | `find [-i] <keyword>` | 検索（`行番号: 内容` 形式で一覧） |
| `indent` | `i` | `indent <line> <text>` | 元の行のインデントを引き継いで中身だけ書き換え |
| `undo` | `u` | `undo` | 取り消し |
| `redo` | | `redo` | やり直し |
| `diff` | | `diff` | 保存時との差分（`+` / `-` 形式） |
| `config` | `cfg` | `config <sub> [args...]` | 設定管理（下記参照） |
| `save` | `s` | `save` | 保存 |
| `quit` | `q` | `quit` / `q!` / `sq` | 終了 / 強制終了 / 保存して終了 |
| `help` | `h` | `help` | コマンド一覧（strict モードでは直前のエラー詳細も表示） |

> **行番号について**: 1始まり。`$` はすべての行指定で「最終行」を意味し、
> 空ファイルの `add $` は先頭として扱われます。行番号を数える必要はありません。

## 検索・置換の詳細

```text
f port                       検索（大文字小文字を区別）
f -i port                    大文字小文字を無視
f "max players"              空白を含むキーワードは二重引用符で

r 3 enabled=true             3行目の "enabled" をすべて "true" に置換
r 3 "hello world" "hi!"      空白を含む語も引用符で置換可能
r 3 "不要な文字" ""           "" = 空への置換（文字列の削除）
r 5 10 http2 off             5〜10行目だけを置換（YAML の特定セクション等）
r all 8080 9090              ファイル全体を一括置換（件数を報告）
r $ debug release            $ = 最終行に対して置換
```

## 複数行入力

ヒアドキュメント（パイプ入力でも対話でも動作、インデントはそのまま保持）:

```console
$ printf 'a 12 << EOF\nlogging:\n  level: debug\nEOF\nsq\n' | ked app.yml
```

1行のコマンドでも `\n` で展開できます（`\\n` でリテラル、`\\t` でタブ）:

```text
e 5 line1\nline2     5行目を2行で置き換え
i 2 a:\n  b: 1       indent + 複数行 → "  a:" と "    b: 1"（相対インデント保持）
```

YAML のインデント数え仕事には `indent`（`i`）が便利です:

```text
  mode: legacy        ← この行に対して
i 2 mode: modern      → "  mode: modern"（インデントを引き継いで書き換え）
```

## 設定（~/.kedrc）

```text
cfg list                    設定一覧
cfg color on|off            ANSI カラー（既定: off）
cfg lang ja|en              表示言語（リアルタイム切替）
cfg strict on|off           エラーを「?」のみで返す
cfg alias <短縮> <コマンド>   独自エイリアス（cfg alias ll view / 削除は off）
cfg hook <save|edit> <cmd>  フック登録（下記）
```

起動オプションと `~/.kedrc` は併用できます（`ked file.yml --color --lang en`）。

## フック

保存・編集をきっかけにシェルコマンドを自動実行できます（**`--allow-hooks` 起動時のみ**）:

```text
cfg hook save yamllint config.yml   # 保存後に構文チェック
cfg hook edit server-reload.sh      # 編集のたびにリロード
cfg hook save off                   # 削除
```

サーバー設定ファイルをリモートから安全に編集するワークフローを想定しています。
フックコマンドはそのままシステムシェルへ渡されます（パス置換などの変数展開はありません）。

## AI エージェント統合

`ked --ai-help` が、LLM にそのまま渡せる高密度な仕様書を出力します
（入出力規約・全構文・エラー挙動・推奨手順・パイプ例を網羅、日英対応）:

```bash
ked --ai-help            # システムプロンプトやツール説明書として貼り付けるだけ
```

エージェントへの推奨ワークフローも仕様書に含まれています:

```text
1. view / find   → 行番号を必ずここから得る（推測しない）
2. edit / i / add << EOF → 変更を適用
3. diff          → 保存前に検証
4. sq            → 保存して終了
```

## Wasm / Java からの利用

```bash
rustup target add wasm32-unknown-unknown
cargo rustc --release --target wasm32-unknown-unknown --lib --crate-type cdylib
# → target/wasm32-unknown-unknown/release/ked.wasm（stable で約78 KB）
#   リリース成果物（nightly 最適化ビルド）は約59 KB
```

リニアメモリ経由の FFI を公開（1呼び出し = 1コマンド、パイプと同一プロトコル）:

| エクスポート | 説明 |
|---|---|
| `ked_alloc(len) -> ptr` | コマンド用バッファ確保 |
| `ked_command(ptr, len) -> n` | 1コマンド実行、出力バイト長を返す |
| `ked_output_ptr() -> ptr` | 出力の読み出し位置 |
| `ked_load(ptr, len)` | 初期内容を設定 |
| `ked_save_len() / ked_save_ptr()` | 現在のバッファ取得 |
| `ked_dirty() / ked_new() / ked_free()` | 状態照会・リセット・解放 |
| `ked_version_ptr() / ked_version_len()` | バージョン文字列 |

```js
// JavaScript
const { instance } = await WebAssembly.instantiateStreaming(fetch("ked.wasm"));
const { memory, ked_alloc, ked_command, ked_output_ptr, ked_free } = instance.exports;

function run(cmd) {
  const bytes = new TextEncoder().encode(cmd);
  const ptr = ked_alloc(bytes.length);
  new Uint8Array(memory.buffer, ptr, bytes.length).set(bytes);
  const n = ked_command(ptr, bytes.length);
  const out = new TextDecoder().decode(new Uint8Array(memory.buffer, ked_output_ptr(), n));
  ked_free(ptr, bytes.length);
  return out;
}
run("view");   // "1: ...\n2: ..."
```

Java（Minecraft プラグイン等）からは [Chicory](https://github.com/dylibso/chicory)
などの Wasm ランタイム経由で同じ関数群を呼び出せます。

## パフォーマンス

| ビルド | `ked` バイナリ | `ked.wasm` |
|---|---|---|
| stable（`cargo build --release`） | 約 277 KB | 約 78 KB |
| **nightly サイズ最適化**（リリース成果物） | **約 145 KB** | **約 59 KB** |

```toml
[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

さらに Nightly ツールチェーンで std 自体を同じ最適化で再ビルドし（`build-std`）、
panic を即中断（`immediate-abort`）にするとバイナリは約半分になります。
リリース成果物はこの方式で、ツールチェーンを日付ピン留めした上でビルドしています:

```bash
rustup toolchain install nightly-2026-12-29 --profile minimal --component rust-src
rustup target add --toolchain nightly-2026-12-29 <target>
RUSTFLAGS="-Zunstable-options -Cpanic=immediate-abort" \
  cargo +nightly-2026-12-29 -Zbuild-std=std build --release --target <target>
```

## 設計思想

| 制約 | 実装 |
|---|---|
| 外部クレート依存ゼロ | `[dependencies]` は空。将来のサプライチェーンリスクもゼロ |
| 画面制御の完全排除 | 純粋なテキスト入出力のみ。低速回線・チャット画面・ログビューアでも崩れない |
| コアと I/O の完全分離 | `src/core.rs` は OS・stdio に触れない純粋エンジン。CLI / Wasm は薄いシェル |
| 極限の軽量性 | 数百 KB のバイナリ、数百 KB 級のメモリフットプリント |

似た道具との違い:

| | ked | ed | sed -i |
|---|---|---|---|
| 得意 | 対話的な正確な行編集（AI/SSH/組込み） | 対話編集 | ストリーム置換 |
| undo / redo | 多段 | 1段階 | なし |
| diff 表示 | あり | なし | なし |
| UI 言語切替 | ja / en | — | — |
| 依存 | 0 | 0 | libc |

## 開発

```bash
cargo test          # 64 tests (unit + integration)
cargo build --release
```

リリースはタグ `v*` のプッシュで GitHub Actions が全ターゲットを自動ビルドし、
Release に添付します（`SHA256SUMS.txt` 付き）。

## ライセンス

[MIT](LICENSE) — Copyright (c) 2026 kamabokoheika
