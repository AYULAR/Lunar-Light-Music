<p align="center">
  <img src="crates/llm-tauri/icons/icon.png" alt="Lunar Light Music icon" width="112" height="112">
</p>

<h1 align="center">Lunar Light Music</h1>

<p align="center">
  Unofficial YouTube Music desktop client for Windows / macOS / Linux, built with a <strong>Rust backend + Tauri v2</strong> frontend.
</p>

<p align="center">
  <a href="https://github.com/AYULAR/Lunar-Light-Music/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/AYULAR/Lunar-Light-Music?style=flat-square"></a>
  <a href="https://github.com/AYULAR/Lunar-Light-Music/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/AYULAR/Lunar-Light-Music/ci.yml?branch=main&style=flat-square&label=CI"></a>
  <img alt="License: GPL-3.0 (app) / MIT (source)" src="https://img.shields.io/badge/license-GPL--3.0%20%28app%29%20%2F%20MIT%20%28source%29-blue?style=flat-square">
  <img alt="Platforms: Windows / macOS / Linux" src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey?style=flat-square">
  <img alt="Built with Rust + Tauri" src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-orange?style=flat-square">
</p>

<p align="center">
  <a href="#english">English</a> | <a href="#ja">日本語</a>
</p>

> **Unofficial project.** Not affiliated with Google or YouTube.
> All artwork and metadata belong to their respective owners.

---

<a id="english"></a>

## English

Lunar Light Music is an ultra-lightweight unofficial YouTube Music desktop client. Playback runs on a **pure Rust audio engine** (`symphonia` + `opus` + `cpal`) instead of a bundled browser engine, and the UI renders in the **OS-native WebView** via Tauri v2 — so it starts fast and stays at ~3 processes and under ~900 MB of RAM even while playing.

The UI and feature set follow [Lunar Music](https://github.com/AYULAR/Lunar-Music) (the Electron predecessor by the same author); this project is the lighter Rust rewrite.

### Why Lunar Light Music?

- **Native speed without Chromium**: No Electron, no bundled browser. Playback, decoding, EQ and the visualizer all run in Rust, keeping CPU usage at ~5% and idle RAM ~850 MB on the same hardware where the Electron predecessor used ~1,400 MB and 10 processes.
- **A full DSP chain, not a wrapper**: 5-band EQ, loudness normalization, silence skipping, crossfade, tempo-preserving semitone pitch shifting and a real-time FFT visualizer — all applied to the raw audio stream before it hits the output device.
- **Private by design**: Listening history and charts are computed locally (SQLite on your disk). Authentication secrets go to the OS keyring (Secret Service) with a `0600` file fallback — never into `settings.json`.
- **Glassmorphic UI designed for desktop**: A purpose-built player UI (not CSS injected into the YouTube Music website), with light/dark themes, artwork-based accent colors and a lightweight mode.

<!-- ### Screenshots

<p align="center"><img src="screenshots/player-dark.jpg" alt="Expanded player (dark theme)" width="860"></p>
<p align="center"><img src="screenshots/home-dark.jpg" alt="Home feed (dark theme)" width="860"></p>
-->

### Features

- **Playback & Audio**
  - Direct audio streaming via `yt-dlp` + Opus, decoded and mixed in pure Rust (no external player)
  - Expanded player / theater mode / mini window, next-track card in the final seconds
  - 5-band EQ, preamp, limiter, loudness normalization, silence skipping, crossfade
  - Playback speed (0.25–4x), tempo-preserving semitone pitch shifting (WSOLA built-in, `librubberband` used automatically when available), A-B repeat
  - Real-time FFT visualizer (bars / wave, 20+ presets, artwork-based color modes)
  - Prefetch of the next track + disk LRU cache for near-instant seeks and restarts
- **Queue & Lyrics**
  - Editable queue (play next, reorder, remove, clear) with shuffle and repeat modes
  - Synced lyrics with click-to-seek, auto-scroll, font sizing and per-track timing offset
  - Timed lyrics saved locally per track
- **Library & Stats**
  - Home feed, quick picks, filtered search (songs / videos / albums / artists / playlists)
  - Artist / album / playlist pages, library (liked songs, albums, playlists), YouTube Music playlist management (create / add / remove / rename)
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
  libasound2-dev libopus-dev libssl-dev pkg-config

cargo build --release -p llm-tauri
./target/release/lunar-light-music-tauri
```

**macOS**: `brew install opus pkg-config`, then the same `cargo build` commands.
**Windows**: Visual Studio Build Tools (C++ workload); WebView2 ships with Windows 10/11.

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
└── llm-tauri/     # Tauri v2 desktop app + glassmorphic UI (frontend/ has no framework)
```

### Benchmark (measured)

Measured on Linux `7.3.6-arch1-2` (x64, AMD Ryzen 7 8840U) playing the same track (`by4SYYWlhEs`):

| Client | Startup (s) | Idle RAM (MB, VmRSS) | Playback RAM (MB) | Playback CPU (%) | Processes | Underruns |
| --- | ---: | ---: | ---: | ---: | :---: | ---: |
| Pear Desktop (Electron) | 1.21 | 1,562.2 | 1,342.5 | 17.1% | 9 / 8 | — |
| Lunar Music (Direct, Electron) | 0.92 | 1,416.1 | 1,507.2 | 9.5% | 8 / 10 | — |
| **Lunar Light Music** | **0.22** | **882.9** | **888.0** | **5.9%** | **3 / 3** | **0** |
| **Lunar Light Music (lightweight mode)** | **0.11** | **848.7** | **852.0** | **4.5%** | **3 / 3** | **0** |

> RAM is the `VmRSS` sum of the process tree. In the background the visualizer, FFT streaming and UI polling stop automatically and only audio keeps playing.
> Startup is measured from process start to window display. For Lunar Light Music the first home screen paint completes in ~0.7 s (about 0.37 s of that is WebKitGTK process initialization, i.e. platform cost present in any GTK webview app).

### Development

```sh
cargo fmt --all                                  # formatting
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                           # Rust unit tests
node --test tests/frontend/*.test.mjs            # frontend unit & IPC contract tests
```

Release builds for Windows / macOS / Linux are generated automatically by GitHub Actions when a `v*` tag is pushed (see `.github/workflows/release.yml`).

### Credits

- [Lunar Music](https://github.com/AYULAR/Lunar-Music) — the Electron predecessor whose UI and feature set this project ports
- [yt-dlp](https://github.com/yt-dlp/yt-dlp), [SponsorBlock](https://sponsor.ajay.app/), [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe), [symphonia](https://github.com/pdeljanov/Symphonia), [cpal](https://github.com/RustAudio/cpal), [Tauri](https://tauri.app/)

---

<a id="ja"></a>

## 日本語

Lunar Light Music は超軽量な非公式 YouTube Music デスクトップクライアントです。再生はブラウザエンジンに頼らず **Pure Rust のオーディオエンジン**（`symphonia` + `opus` + `cpal`）で行い、UI は Tauri v2 の **OS 標準 WebView** で描画します。そのため起動が速く、再生中でもプロセス数 3・RAM 約 900 MB 未満に収まります。

UI と機能セットは同じ作者の Electron 版 [Lunar Music](https://github.com/AYULAR/Lunar-Music) を踏襲しており、本プロジェクトはその Rust による軽量リライトです。

### Lunar Light Music の特徴

- **Chromium なしのネイティブ性能**: Electron も同梱ブラウザもなし。デコード・イコライザー・ビジュアライザーまで全て Rust で処理し、Electron 版が約 1,400 MB / 10 プロセスだったのに対し約 850 MB / 3 プロセスで動作します。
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
  - 編集可能なキュー（次に再生 / 並べ替え / 削除 / クリア）、シャッフル・リピート
  - 同期歌詞（行クリックでシーク、自動スクロール、文字サイズ、曲ごとのタイミング補正）
- **ライブラリ・統計**
  - ホーム / クイックピック / フィルタ付き検索（曲・動画・アルバム・アーティスト・プレイリスト）
  - アーティスト / アルバム / プレイリスト詳細、ライブラリ、YouTube Music プレイリスト管理（作成・追加・削除・名前変更）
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
  libasound2-dev libopus-dev libssl-dev pkg-config

cargo build --release -p llm-tauri
./target/release/lunar-light-music-tauri
```

**macOS**: `brew install opus pkg-config` 後に同じ `cargo build` コマンドを実行します。
**Windows**: Visual Studio Build Tools（C++ ワークロード）。WebView2 は Windows 10/11 に同梱されています。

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
└── llm-tauri/     # Tauri v2 デスクトップアプリ + ガラス調 UI（frontend/ はフレームワークなし）
```

### ベンチマーク(実測値)

同一環境（Linux `7.3.6-arch1-2` x64 / AMD Ryzen 7 8840U）・同一楽曲（`by4SYYWlhEs`）での実測です。

| クライアント | 起動時間 | アイドル RAM (VmRSS) | 再生時 RAM | 再生時 CPU | プロセス数 | 音飛び |
| --- | ---: | ---: | ---: | ---: | :---: | ---: |
| Pear Desktop (Electron) | 1.21秒 | 1,562.2 MB | 1,342.5 MB | 17.1% | 9 / 8 | — |
| Lunar Music (Direct, Electron) | 0.92秒 | 1,416.1 MB | 1,507.2 MB | 9.5% | 8 / 10 | — |
| **Lunar Light Music** | **0.22秒** | **882.9 MB** | **888.0 MB** | **5.9%** | **3 / 3** | **0回** |
| **Lunar Light Music (軽量モード)** | **0.11秒** | **848.7 MB** | **852.0 MB** | **4.5%** | **3 / 3** | **0回** |

> メモリ値はプロセスツリー全体の `VmRSS` 合計です。バックグラウンド時はビジュアライザー・FFT 送信・UI ポーリングを自動停止し、音声再生のみ継続します。
> 起動時間はプロセス起動からウィンドウ表示までです。Lunar Light Music はホーム画面の初期描画完了まで約 0.7 秒(このうち約 0.37 秒は WebKitGTK プロセスの初期化=どの GTK webview アプリでも発生するプラットフォーム分)です。

### 開発

```sh
cargo fmt --all                                  # フォーマット
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                           # Rust ユニットテスト
node --test tests/frontend/*.test.mjs            # フロントエンド ユニット・IPC 契約テスト
```

`v*` タグの push をトリガーに、GitHub Actions が Windows / macOS / Linux 向けリリースビルドを自動生成します（`.github/workflows/release.yml`）。

### クレジット

- [Lunar Music](https://github.com/AYULAR/Lunar-Music) — 本プロジェクトが移植元とする Electron 版先行プロジェクト
- [yt-dlp](https://github.com/yt-dlp/yt-dlp)、[SponsorBlock](https://sponsor.ajay.app/)、[rustypipe](https://code.thetadev.de/ThetaDev/rustypipe)、[symphonia](https://github.com/pdeljanov/Symphonia)、[cpal](https://github.com/RustAudio/cpal)、[Tauri](https://tauri.app/)

---

## ライセンス / License

自作のソースコードは [MIT License](./LICENSE) です。配布するアプリは GPL-3.0 の [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe) を組み込んでいるため、アプリ全体を [GNU General Public License v3.0](./LICENSE-GPL-3.0) の条件で配布します。各リリースのソースコードは、同じ番号の[タグ](https://github.com/AYULAR/Lunar-Light-Music/tags)にあります。ほかの部品のライセンスは [THIRD-PARTY-LICENSES.txt](./THIRD-PARTY-LICENSES.txt) にまとめています。

Our own source code is under the [MIT License](./LICENSE). The distributed app includes [rustypipe](https://code.thetadev.de/ThetaDev/rustypipe) (GPL-3.0), so the app as a whole is distributed under the [GNU General Public License v3.0](./LICENSE-GPL-3.0). The source of each release is at the [tag](https://github.com/AYULAR/Lunar-Light-Music/tags) with the same number. The licenses of the other components are in [THIRD-PARTY-LICENSES.txt](./THIRD-PARTY-LICENSES.txt).

## 免責事項 / Disclaimer

本ソフトウェアは非公式のサードパーティ製クライアントであり、Google LLC または YouTube / YouTube Music とは一切関係ありません。This is an unofficial third-party client and is not affiliated with, endorsed by, or connected to Google LLC or YouTube Music.

> 過去の `egui` 単体版フロントエンドは git タグ [`archive-egui`](../../tree/archive-egui) に保存されています。
