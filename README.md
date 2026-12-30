<p align="center">
  <img src="crates/llm-desktop/icons/icon.png" alt="Lunar Light Music icon" width="112" height="112">
</p>

<h1 align="center">Lunar Light Music</h1>

<p align="center">
  Unofficial YouTube Music desktop client for Windows / macOS / Linux, written in <strong>Rust, down to the screens</strong>.
</p>

<p align="center">
  <a href="https://github.com/AYULAR/Lunar-Light-Music/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/AYULAR/Lunar-Light-Music?style=flat-square"></a>
  <a href="https://github.com/AYULAR/Lunar-Light-Music/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/AYULAR/Lunar-Light-Music/ci.yml?branch=main&style=flat-square&label=CI"></a>
  <img alt="License: GPL-3.0 (app) / MIT (source)" src="https://img.shields.io/badge/license-GPL--3.0%20%28app%29%20%2F%20MIT%20%28source%29-blue?style=flat-square">
  <img alt="Platforms: Windows / macOS / Linux" src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey?style=flat-square">
  <img alt="Built with Rust + Slint" src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Slint-orange?style=flat-square">
</p>

<p align="center">
  <a href="https://ayular.github.io/Lunar-Light-Music/"><strong>See what it looks like / 紹介ページ</strong></a>
</p>

<p align="center">
  <a href="#english">English</a> | <a href="#ja">日本語</a>
</p>

> **Unofficial project.** Not affiliated with Google or YouTube.
> All artwork and metadata belong to their respective owners.

<p align="center"><img src="screenshots/player-dark.jpg" alt="Player, dark theme / 再生画面（ダークテーマ）" width="860"></p>
<p align="center">
  <img src="screenshots/home-dark.jpg" alt="Home page, dark theme / ホーム画面（ダークテーマ）" width="284">
  <img src="screenshots/lyrics-light.jpg" alt="Lyrics, light theme / 歌詞（ライトテーマ）" width="284">
  <img src="screenshots/stats-light.jpg" alt="Listening stats, light theme / 統計（ライトテーマ）" width="284">
</p>
<p align="center"><sub>The songs and covers are made up. / 曲とジャケットは見本です。</sub></p>

---

<a id="english"></a>

## English

Lunar Light Music is a light, unofficial YouTube Music desktop client. Playback runs on a **pure Rust audio engine** (`symphonia` + `opus` + `cpal`), and since v0.3.0 the screens are drawn by the app itself with [Slint](https://slint.dev/). There is no web page and no browser engine behind them: one process, about 120 MB of RAM while playing.

The UI and feature set follow [Lunar Music](https://github.com/AYULAR/Lunar-Music) (the Electron predecessor by the same author); this project is the lighter Rust rewrite.

### Why Lunar Light Music?

- **No browser inside**: Not Electron, and no WebView either. The screens, decoding, EQ and the visualizer are all one Rust program. Only the window to sign in uses the WebView of the system, as a separate program that ends with the window.
- **A full DSP chain, not a wrapper**: 5-band EQ, loudness normalization, silence skipping, crossfade, tempo-preserving semitone pitch shifting and a real-time FFT visualizer — all applied to the raw audio stream before it hits the output device.
- **Private by design**: Listening history and charts are computed locally (SQLite on your disk). Authentication secrets go to the OS keyring (Secret Service) with a `0600` file fallback — never into `settings.json`.
- **Glassmorphic UI designed for desktop**: A purpose-built player UI (not CSS injected into the YouTube Music website), with light/dark themes, artwork-based accent colors and a lightweight mode.

### Features

- **Playback & Audio**
  - Direct audio streaming via `yt-dlp` + Opus, decoded and mixed in pure Rust (no external player)
  - Expanded player / theater mode / mini window, next-track card in the final seconds
  - 5-band EQ, preamp, limiter, loudness normalization, silence skipping, crossfade
  - Playback speed (0.25–4x), tempo-preserving semitone pitch shifting (WSOLA built-in, `librubberband` used automatically when available), A-B repeat
  - Real-time FFT visualizer (bars / wave, 20+ presets, artwork-based color modes)
  - Prefetch of the next track + disk LRU cache for near-instant seeks and restarts
- **Queue & Lyrics**
  - Editable queue (play next, reorder, remove, clear) with shuffle and repeat modes; similar songs follow its last one
  - Synced lyrics with click-to-seek, auto-scroll, font sizing and per-track timing offset
  - Lyrics search by hand across every source at once, and timed lyrics saved locally per track
- **Library & Stats**
  - Home feed, quick picks, filtered search (songs / videos / albums / artists / playlists)
  - Artist / album / playlist pages, library (liked songs, albums, playlists), YouTube Music playlist management (create / rename, add to several at once, remove with undo), search and sorting inside a playlist
  - Compare a song with its original and with others who sing it (utattemita covers)
  - Share a song as a picture (copy or save) or as a link
  - YouTube Music account history sync (opt-in)
  - Local listening stats tab: play counts, listening time, hourly / weekday charts, top tracks & artists
- **Integrations & Extras**
  - Discord Rich Presence (status, timestamps, buttons)
  - Last.fm scrobbling (with in-app auth)
  - SponsorBlock segment skipping (configurable categories)
  - Track downloads via bundled `yt-dlp` + `ffmpeg`
  - MPRIS (Linux) and global media keys, single-instance enforcement
  - Sleep timer (minutes / end of track), update checker with GitHub Releases link
  - Pear-compatible local HTTP API (`127.0.0.1:26538`)
  - Light / dark / system themes, reduce-motion and low-power modes, remappable shortcuts (`?`)

### Download

Prebuilt binaries are available on [GitHub Releases](https://github.com/AYULAR/Lunar-Light-Music/releases). Bundled packages ship with `yt-dlp` and `ffmpeg` — no extra runtime dependencies.

| Platform | Assets |
| --- | --- |
| Windows x64 | `*-x64-setup.exe` (NSIS installer) · `*-windows-x64-portable.zip` |
| Linux x64 | `*.AppImage` · `*_amd64.deb` |
| macOS (Apple Silicon) | `*_aarch64.dmg` · `*-macos.zip` |

> Windows builds are unsigned. If SmartScreen appears, select **More info → Run anyway**.
> macOS builds target Apple Silicon (arm64).
> **What has been tried**: v0.3.0 is new inside. Day-to-day use has been tried on Linux only. On Windows and macOS it has only been checked on GitHub's machines, not on a real computer: the update from v0.2.8 with settings and login kept, the start, the screens, and that the window to sign in opens. Sound output, media keys, the tray icon and an actual sign-in are unconfirmed there.
> **macOS** asks after every update whether the app may use the keychain, where your login is kept. Choose **Always Allow**. Please [report](https://github.com/AYULAR/Lunar-Light-Music/issues) what does not work; [v0.2.8](https://github.com/AYULAR/Lunar-Light-Music/releases/tag/v0.2.8) stays available and uses the same settings.
> On first launch you can sign in to YouTube Music from the settings page to sync your library and history — playback also works without signing in.

### Requirements

- **Bundled builds** (GitHub Releases): nothing else needed.
- **Running from source / plain binary**: [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) must be available in `PATH` (bundled `ffmpeg` is included with release packages).
- Pitch shifting uses `librubberband` when present (mainly Linux) and otherwise falls back to the built-in WSOLA implementation.

### Build from source

Requires a Rust stable toolchain (`rustup`).

**Linux** (Debian / Ubuntu example):

```sh
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf \
  libasound2-dev libopus-dev libssl-dev libfontconfig1-dev pkg-config

cargo build --release -p llm-desktop -p llm-login
./target/release/lunar-light-music-tauri
```

**macOS**: `brew install opus pkg-config`, then the same `cargo build` commands.
**Windows**: Visual Studio Build Tools (C++ workload); WebView2 (for the window to sign in) ships with Windows 10/11.

### Local HTTP API

Enable **API server** in Settings to expose a Pear-compatible API on `127.0.0.1:26538` (Host header validation, optional `apiToken` / `LUNAR_API_TOKEN` Bearer auth). Endpoints cover transport and queue control:

```text
GET  /state /song /song-info /like-state /queue-info /repeat-mode /volume /search?q=
POST /play /pause /toggle-play /next /previous /like /dislike
     /seek-to /go-back /go-forward /volume /shuffle /switch-repeat /play-song /queue
```

### Architecture

```text
crates/
├── llm-core/      # Shared domain types (Track, Queue, Settings, key bindings)
├── llm-audio/     # Decode + DSP (EQ, normalization, crossfade, pitch, FFT) + cpal output
├── llm-ytm/       # YouTube Music search / feeds / auth (InnerTube) + yt-dlp resolution + lyrics + SponsorBlock
├── llm-storage/   # SQLite stats + auth store (keyring / 0600 file) + disk caches
├── llm-api/       # Local HTTP API + Discord RPC + Last.fm + update checker
├── llm-desktop/   # The app: its screens (Slint, ui/) and what connects them to the parts above
└── llm-login/     # The window to sign in, a program of its own (system WebView)
```

### Benchmark (measured)

Measured on one machine (Linux x64 / AMD Ryzen 7 8840U), both versions the same way in the same session, without an account, median of 7 starts.

| | v0.2.8 (WebView) | **v0.3.0 (Rust)** |
| --- | ---: | ---: |
| Start until the home page is complete | 1.08 s | **0.75 s** |
| RAM after the start | 323 MB | **108 MB** |
| RAM while playing | 343 MB | **122 MB** |
| RAM after 10 minutes of use | 561 MB | **124 MB** |
| Processes | 3 | **1** |

> RAM is the PSS + swap of all processes of the app, which counts shared memory once. As a sum of `VmRSS`, the way earlier versions of this page gave it, it is 180 MB against 541 MB while playing. Not measured on Windows and macOS.

### Development

```sh
cargo fmt --all                                  # formatting
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                           # Rust unit tests
```

Release builds for Windows / macOS / Linux are generated automatically by GitHub Actions when a `v*` tag is pushed (see `.github/workflows/release.yml`).

### Credits

- [Lunar Music](https://github.com/AYULAR/Lunar-Music) — the Electron predecessor whose UI and feature set this project ports
- [yt-dlp](https://github.com/yt-dlp/yt-dlp), [SponsorBlock](https://sponsor.ajay.app/), [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe), [symphonia](https://github.com/pdeljanov/Symphonia), [cpal](https://github.com/RustAudio/cpal), [Slint](https://slint.dev/), [Tauri](https://tauri.app/) (bundler, and the screens up to v0.2.8)

---

<a id="ja"></a>

## 日本語

Lunar Light Music は軽量な非公式 YouTube Music デスクトップクライアントです。再生は **Pure Rust のオーディオエンジン**（`symphonia` + `opus` + `cpal`）で行い、v0.3.0 からは画面も [Slint](https://slint.dev/) を使ってアプリ自身が描いています。裏に Web ページもブラウザエンジンもなく、1 プロセス、再生中のメモリは約 120 MB です。

UI と機能セットは同じ作者の Electron 版 [Lunar Music](https://github.com/AYULAR/Lunar-Music) を踏襲しており、本プロジェクトはその Rust による軽量リライトです。

### Lunar Light Music の特徴

- **ブラウザを抱えていない**: Electron でも WebView でもありません。画面、デコード、イコライザー、ビジュアライザーまで 1 つの Rust プログラムです。ログイン画面だけは OS 標準の WebView を使いますが、別の小さなプログラムで、窓を閉じると終わります。
- **ラッパーではない完全な DSP**: 5 バンド EQ、ラウドネス正規化、無音スキップ、クロスフェード、テンポ維持の半音単位キー変更、リアルタイム FFT ビジュアライザーを、出力前の生音声ストリームに適用します。
- **プライバシー第一**: 再生履歴・統計は端末内の SQLite のみで集計。認証情報は OS キーリング（Secret Service）優先、不可環境では権限 `0600` の専用ファイルに保存され、`settings.json` には書き込まれません。
- **デスクトップ専用に設計されたガラス調 UI**: 公式サイトへの CSS 後付けではなく独自に組み上げたプレイヤー。ライト / ダークテーマ、ジャケット連動アクセント、軽量モードを備えます。

### 主な機能

- **再生・オーディオ**
  - `yt-dlp` + Opus による直接ストリーミング再生（外部プレイヤー不要、Pure Rust でデコード）
  - 拡大プレイヤー / シアターモード / ミニウィンドウ、終端 5 秒の次曲カード
  - 5 バンド EQ、プリエンプ、リミッター、ラウドネス正規化、無音スキップ、クロスフェード
  - 再生速度 (0.25–4x)、テンポ維持の半音キー変更（内蔵 WSOLA、`librubberband` があれば自動使用）、A-B リピート
  - リアルタイム FFT ビジュアライザー（バー / 波形、20+ プリセット、ジャケット連動カラー）
  - 次曲プリフェッチ + ディスク LRU キャッシュによる即時シーク・再再生
- **キュー・歌詞**
  - 編集可能なキュー（次に再生 / 並べ替え / 削除 / クリア）、シャッフル・リピート。最後の曲のあとは似た曲が続く
  - 同期歌詞（行クリックでシーク、自動スクロール、文字サイズ、曲ごとのタイミング補正）
  - 歌詞が見つからない曲は、すべての提供元をまとめて手動で検索
- **ライブラリ・統計**
  - ホーム / クイックピック / フィルタ付き検索（曲・動画・アルバム・アーティスト・プレイリスト）
  - アーティスト / アルバム / プレイリスト詳細、ライブラリ、YouTube Music プレイリスト管理（作成・名前変更、複数のリストへまとめて追加、削除と「元に戻す」）、プレイリスト内の検索と並べ替え
  - 歌ってみたの聴き比べ（原曲と、ほかの歌ってみたを並べる）
  - 曲の共有（カードの画像をコピー / 保存、またはリンク）
  - YouTube Music アカウントの再生履歴同期（任意）
  - ローカル集計の統計タブ（再生回数・再生時間・時間帯 / 曜日グラフ・よく聴いた曲 / アーティスト）
- **連携・その他**
  - Discord Rich Presence / Last.fm スクロブリング / SponsorBlock セグメントスキップ
  - 同梱 `yt-dlp` + `ffmpeg` による曲のダウンロード
  - MPRIS（Linux）・グローバルメディアキー・単一インスタンス
  - スリープタイマー（分数指定 / 曲の終わりで）、GitHub Releases へのリンク付き更新チェッカー
  - Pear 互換ローカル HTTP API（`127.0.0.1:26538`）
  - ライト / ダーク / システムテーマ、低負荷モード、キーバインド変更（`?` で一覧）

### ダウンロード

ビルド済みバイナリは [GitHub Releases](https://github.com/AYULAR/Lunar-Light-Music/releases) から入手できます。配布版には `yt-dlp` と `ffmpeg` が同梱されており、追加の依存はありません。

| プラットフォーム | 配布ファイル |
| --- | --- |
| Windows x64 | `*-x64-setup.exe`（NSIS インストーラー）· `*-windows-x64-portable.zip` |
| Linux x64 | `*.AppImage` · `*_amd64.deb` |
| macOS（Apple Silicon） | `*_aarch64.dmg` · `*-macos.zip` |

> Windows 版は未署名のため、SmartScreen が表示された場合は **「詳細情報」→「実行」** を選択してください。
> macOS 版は Apple Silicon（arm64）向けです。
> **確かめた範囲**: v0.3.0 は中身が新しくなった版です。ふだん使いの動作は Linux でだけ確かめています。Windows と macOS は GitHub のマシンで確かめただけで、実機では試していません。確かめたのは、v0.2.8 からの更新で設定とログインが残ること、起動、画面の表示、ログイン画面が開くことです。音の出力、メディアキー、トレイアイコン、実際のログインは、この 2 つでは未確認です。
> **macOS** では、更新のたびに、ログイン情報をしまっているキーチェーンを使ってよいか尋ねられます。**「常に許可」**を選んでください。動かない所があれば[知らせてください](https://github.com/AYULAR/Lunar-Light-Music/issues)。[v0.2.8](https://github.com/AYULAR/Lunar-Light-Music/releases/tag/v0.2.8) も引き続き入手でき、同じ設定をそのまま使えます。
> 初回起動時に設定ページから YouTube Music にログインするとライブラリや履歴を同期できます（未ログインのまま再生も可能です）。

### 必要なもの

- **配布版**（GitHub Releases）: 追加インストール不要です。
- **ソースから実行する場合**: [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) を `PATH` に用意してください（リリースパッケージには `ffmpeg` も同梱されます）。
- ピッチ（半音）変更は `librubberband` がある環境（主に Linux）では高品質版を使用し、ない環境では内蔵 WSOLA 実装へ自動フォールバックします。

### ソースからビルド

Rust の stable ツールチェーン（`rustup`）が必要です。

**Linux**（Debian / Ubuntu 例）:

```sh
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf \
  libasound2-dev libopus-dev libssl-dev libfontconfig1-dev pkg-config

cargo build --release -p llm-desktop -p llm-login
./target/release/lunar-light-music-tauri
```

**macOS**: `brew install opus pkg-config` 後に同じ `cargo build` コマンドを実行します。
**Windows**: Visual Studio Build Tools（C++ ワークロード）。ログイン画面に使う WebView2 は Windows 10/11 に同梱されています。

### ローカル HTTP API

設定で「APIサーバー」を有効にすると、`127.0.0.1:26538` で Pear 互換の API を利用できます（Host ヘッダー検証、任意の `apiToken` / `LUNAR_API_TOKEN` Bearer 認証に対応）。取得や再生制御は以下のエンドポイントで行えます。

```text
GET  /state /song /song-info /like-state /queue-info /repeat-mode /volume /search?q=
POST /play /pause /toggle-play /next /previous /like /dislike
     /seek-to /go-back /go-forward /volume /shuffle /switch-repeat /play-song /queue
```

### ワークスペース構成

```text
crates/
├── llm-core/      # 共通ドメイン型（Track, Queue, Settings, キーバインド）
├── llm-audio/     # デコード + DSP（EQ / 正規化 / クロスフェード / ピッチ / FFT）+ cpal 出力
├── llm-ytm/       # YouTube Music 検索・フィード・認証 (InnerTube) + yt-dlp URL 解決 + 歌詞 + SponsorBlock
├── llm-storage/   # SQLite 統計 + 認証ストア（キーリング / 0600 ファイル）+ ディスクキャッシュ
├── llm-api/       # ローカル HTTP API + Discord RPC + Last.fm + 更新チェッカー
├── llm-desktop/   # アプリ本体。画面（Slint、ui/）と、上の部品とのつなぎ
└── llm-login/     # ログイン画面だけの小さなプログラム（OS 標準の WebView）
```

### ベンチマーク(実測値)

同じパソコン（Linux x64 / AMD Ryzen 7 8840U）で、両方の版を続けて同じ方法で測りました。未ログイン、起動は 7 回の中央値です。

| | v0.2.8（WebView 版） | **v0.3.0（Rust 版）** |
| --- | ---: | ---: |
| 起動からホーム画面がそろうまで | 1.08 秒 | **0.75 秒** |
| 起動直後のメモリ | 323 MB | **108 MB** |
| 再生中のメモリ | 343 MB | **122 MB** |
| 10 分使ったあとのメモリ | 561 MB | **124 MB** |
| プロセス数 | 3 | **1** |

> メモリは、アプリの全プロセスの PSS とスワップの合計です（共有分を二重に数えません）。以前このページに載せていた `VmRSS` の合計では、再生中で 180 MB と 541 MB です。Windows と macOS では測っていません。

### 開発

```sh
cargo fmt --all                                  # フォーマット
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                           # Rust ユニットテスト
```

`v*` タグの push をトリガーに、GitHub Actions が Windows / macOS / Linux 向けリリースビルドを自動生成します（`.github/workflows/release.yml`）。

### クレジット

- [Lunar Music](https://github.com/AYULAR/Lunar-Music) — 本プロジェクトが移植元とする Electron 版先行プロジェクト
- [yt-dlp](https://github.com/yt-dlp/yt-dlp)、[SponsorBlock](https://sponsor.ajay.app/)、[rustypipe](https://code.thetadev.de/ThetaDev/rustypipe)、[symphonia](https://github.com/pdeljanov/Symphonia)、[cpal](https://github.com/RustAudio/cpal)、[Slint](https://slint.dev/)、[Tauri](https://tauri.app/)（パッケージ作成と、v0.2.8 までの画面）

---

## ライセンス / License

自作のソースコードは [MIT License](./LICENSE) です。配布するアプリは GPL-3.0 の [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe) を組み込んでいるため、アプリ全体を [GNU General Public License v3.0](./LICENSE-GPL-3.0) の条件で配布します。各リリースのソースコードは、同じ番号の[タグ](https://github.com/AYULAR/Lunar-Light-Music/tags)にあります。ほかの部品のライセンスは [THIRD-PARTY-LICENSES.txt](./THIRD-PARTY-LICENSES.txt) にまとめています。

Our own source code is under the [MIT License](./LICENSE). The distributed app includes [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe) (GPL-3.0), so the app as a whole is distributed under the [GNU General Public License v3.0](./LICENSE-GPL-3.0). The source of each release is at the [tag](https://github.com/AYULAR/Lunar-Light-Music/tags) with the same number. The licenses of the other components are in [THIRD-PARTY-LICENSES.txt](./THIRD-PARTY-LICENSES.txt).

## 免責事項 / Disclaimer

本ソフトウェアは非公式のサードパーティ製クライアントであり、Google LLC または YouTube / YouTube Music とは一切関係ありません。This is an unofficial third-party client and is not affiliated with, endorsed by, or connected to Google LLC or YouTube Music.

> v0.2.8 までの Tauri 版の画面は git タグ [`archive-tauri`](../../tree/archive-tauri) に、さらに前の `egui` 単体版フロントエンドは [`archive-egui`](../../tree/archive-egui) に保存されています。
