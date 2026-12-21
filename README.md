# Lunar Light Music

[AYULAR/Lunar-Music](https://github.com/AYULAR/Lunar-Music) をベースに、**Rust バックエンド + Tauri v2 フロントエンド** で再構築した超軽量 YouTube Music デスクトップクライアントです。  
本家 Electron 版のガラス調 UI・使い心地をそのまま移植しつつ、Chromium 同梱を廃止し Pure Rust オーディオエンジン（`symphonia` + `opus` + `cpal` + `ringbuf` + `rubato`）と OS 標準 WebView（Tauri v2）で軽量・高速に動作します。

> **Lunar Light** = **「Lunar Light（月光）」** × **「Light（超軽量）」**

---

## 実測ベンチマーク / Benchmark

同一環境（2026-12-19 実測 / Linux 7.3.6-arch1-2 x64 / AMD Ryzen 7 8840U w/ Radeon 780M Graphics / 同一楽曲 `by4SYYWlhEs`）での実測比較：

| アプリ / App | 起動時間 / Startup | アイドル RAM (VmRSS) | 再生時 RAM (VmRSS) | 再生時 CPU | プロセス数 (待機 / 再生) | 音飛び / Underruns |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Pear Desktop** (Official WebView) | 1.21 s | 1,562.2 MB | 1,342.5 MB | 17.1% | 9 / 8 | — |
| **本家 Lunar Music** (Guest Engine) | 0.35 s | 1,987.1 MB | 1,798.7 MB | 14.7% | 10 / 10 | — |
| **本家 Lunar Music** (Direct Engine) | 0.92 s | 1,416.1 MB | 1,507.2 MB | 9.5% | 8 / 10 | — |
| **Lunar Light Music** (Tauri v2 通常) | **0.22 s** | **882.9 MB** | **888.0 MB** | **5.9%** | **3 / 3** | **0 回** |
| **Lunar Light Music** (Tauri v2 軽量) | **0.11 s** | **848.7 MB** | **852.0 MB** | **4.5%** | **3 / 3** | **0 回** |

> 計測条件：`起動時間` は Electron/Pear では CDP ターゲット準備完了、Tauri ではローカル API 応答準備完了までの時間です。  
> バックグラウンド（非表示・最小化）時はビジュアライザー描画・FFT 送信・UI ポーリングを自動停止し、音声再生のみ低負荷で継続します。  
> 過去の `egui` 単体版フロントエンドは git タグ [`archive-egui`](../../tree/archive-egui) に保存されています（`git checkout archive-egui` で参照可能）。

---

## 主な機能 / Features

- **Pure Rust オーディオ再生 & DSP** (`llm-audio`)
  - `symphonia` + `opus` + `cpal` + `ringbuf` + `rubato` による直接再生（外部 `mpv` 不要）
  - 5 バンドイコライザー、ラウドネス正規化、無音スキップ、A-B リピート、再生速度・キー変更、クロスフェード、リアルタイム FFT ビジュアライザー
  - プリフェッチ + チャンクキャッシュ + ディスク LRU キャッシュ
- **本家 `Lunar-Music` 移植 UI** (`llm-tauri`)
  - `backdrop-filter: blur()` による本物のガラス調デザイン（ライト / ダーク / 軽量モード・シアターモード）
  - ホーム / 検索 / ライブラリ / 統計 / 設定 / キュー / 同期歌詞パネル
- **3 段ハイブリッド認証** (`llm-ytm` + `llm-storage`)
  1. 普段のブラウザからのワンクリック Cookie 自動抽出（`yt-dlp` Python モジュール経由）
  2. `cookies.txt`（Netscape 形式）読み込み / Cookie ヘッダー貼り付け
  3. Tauri ログイン用サブウィンドウ（WebView 永続プロファイル）
  - 認証情報は OS キーリング（Secret Service）優先、利用できない環境では権限 `0600` の専用ファイルへ安全に保存（`settings.json` には保存しません）
- **外部連携・API** (`llm-api`)
  - Pear 互換ローカル HTTP API (`127.0.0.1:26538`)
  - Discord Rich Presence / Last.fm / SponsorBlock / ダウンロード機能

---

## ダウンロード / Download

Windows（NSIS インストーラー / ポータブル zip）・macOS（`.dmg` / `.zip`）・Linux（`AppImage`）のビルド済みバイナリは [GitHub Releases](https://github.com/AYULAR/Lunar-Light-Music/releases) から入手できます（配布パッケージには `yt-dlp` と `ffmpeg` が同梱されています）。

> Windows 版は未署名のため、SmartScreen が表示された場合は **「詳細情報」→「実行」** を選択してください。

---

## 必須ツール / Requirements

### 実行時 / Runtime
- 配布版（GitHub Releases）には `yt-dlp` / `ffmpeg` が同梱されているため追加インストール不要です。ソースからビルドして直接起動する場合は [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) を `PATH` に用意してください。
- ピッチ（半音）変更は、システムに `librubberband` がある環境（主に Linux）では高品質版を使い、それ以外の環境では Pure Rust の WSOLA 実装に自動フォールバックします（同梱はされません）。

### ソースからビルドする場合 / Building from Source
- Rust ツールチェーン（`rustup` / `cargo` stable）
- **Linux** の場合、以下の開発ライブラリが必要です（Debian / Ubuntu 例）：
  ```sh
  sudo apt-get install -y \
    libwebkit2gtk-4.1-dev \
    libappindicator3-dev \
    librsvg2-dev \
    patchelf \
    libasound2-dev \
    libopus-dev \
    libssl-dev \
    pkg-config
  ```
- **macOS** の場合：`brew install opus pkg-config`

---

## ビルド・起動方法 / Build & Run

```sh
# リポジトリをクローン
git clone https://github.com/AYULAR/Lunar-Light-Music.git
cd Lunar-Light-Music

# ワークスペースのチェック & テスト
cargo check --workspace
cargo test --workspace

# Tauri v2 リリースビルド
cargo build --release -p llm-tauri

# 起動
./target/release/lunar-light-music-tauri
```

### Linux デスクトップランチャー登録 / Desktop Entry (Linux)

ランチャー（Rofi / Wofi / アプリ一覧等）から起動するには、[`packaging/lunar-light-music.desktop`](packaging/lunar-light-music.desktop) の `Exec` / `Icon` パスを環境に合わせて調整し、`~/.local/share/applications/` へ配置してください。

```sh
cp packaging/lunar-light-music.desktop ~/.local/share/applications/
update-desktop-database ~/.local/share/applications
```

---

## ワークスペース構成 / Workspace Architecture

```text
Lunar-Light-Music/
├── Cargo.toml
├── crates/
│   ├── llm-core/      # 共通ドメイン型（Track, Queue, PlaybackState, Settings, Event）
│   ├── llm-audio/     # デコード・DSP（EQ / 正規化 / 無音スキップ / クロスフェード / FFT）・cpal 出力
│   ├── llm-ytm/       # rustypipe 検索・フィード + yt-dlp URL 解決 + 歌詞 + SponsorBlock + Cookie 認証
│   ├── llm-storage/   # SQLite 履歴・統計 + AuthStore (Keyring / 0600) + ディスクキャッシュ
│   ├── llm-api/       # Pear 互換ローカル HTTP API (127.0.0.1:26538) + Discord RPC + Last.fm
│   └── llm-tauri/     # Tauri v2 デスクトップアプリ & 本家 Lunar-Music UI 移植
└── packaging/         # Linux デスクトップエントリ定義
```

---

## English Summary

**Lunar Light Music** is an ultra-lightweight unofficial YouTube Music desktop client built with a **Rust backend + Tauri v2 frontend**, ported from [AYULAR/Lunar-Music](https://github.com/AYULAR/Lunar-Music).

- **Why**: Keeps the glassmorphic UI and features of Lunar Music while replacing Chromium/Electron with OS-native WebView (Tauri v2) and a pure Rust audio pipeline (`symphonia`, `opus`, `cpal`, `ringbuf`, `rubato`).
- **Performance**: `0.22s` startup (`0.11s` lightweight), `888.0 MB` RSS (`852.0 MB` lightweight), `5.9%` CPU (`4.5%` lightweight), `3` processes, `0` audio underruns (vs Lunar Music Direct/Electron: `0.92s`, `1,507.2 MB`, `9.5%` CPU, `10` processes).
- **Archive**: The legacy standalone `egui` frontend is preserved at the [`archive-egui`](../../tree/archive-egui) git tag.
- **Prerequisites**: `yt-dlp` must be available in `PATH` at runtime.

---

## ライセンス・免責事項 / License & Disclaimer

- **License**: [MIT License](./LICENSE)
- **Disclaimer**: 本ソフトウェアは非公式のサードパーティ製クライアントであり、Google LLC または YouTube / YouTube Music とは一切関係ありません。This is an unofficial third-party client and is not affiliated with, endorsed by, or connected to Google LLC or YouTube Music.
