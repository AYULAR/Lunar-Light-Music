//! The settings page: its lines are made here from the settings.
use std::rc::Rc;
use std::time::Duration;

use llm_api::UpdateStatus;
use llm_core::{
    display_key_label, effective_key_bindings, AiSongs, AppSettings, AudioCodecPreference,
    ThemeMode, VizColorMode, VizStyle, KEY_ACTION_DEFS,
};
use slint::{Color, Model, ModelRc, SharedString, TimerMode, VecModel};

use crate::{on_ui, viz, App, KeyLine, SetCell, SetGroup, SetLine};

const EQ: [(&str, [f32; 5]); 4] = [
    ("フラット", [0., 0., 0., 0., 0.]),
    ("低音ブースト", [6., 4., 1., -1., -2.]),
    ("ボーカル", [-2., 1., 4., 3., 1.]),
    ("高音ブースト", [-2., -1., 1., 4., 6.]),
];
/// Name, label, sensitivity, response, contrast, ceiling.
const VIZ: [(&str, &str, [f32; 4]); 3] = [
    ("calm", "控えめ", [0.85, 25., 1.05, 0.85]),
    ("standard", "標準", [1.15, 65., 1.15, 1.]),
    ("aggressive", "激しい", [2.2, 92., 1.05, 1.35]),
];
const SPEEDS: [f32; 6] = [0.5, 0.75, 1., 1.25, 1.5, 2.];
const CACHE_MB: [u64; 7] = [64, 128, 256, 512, 1024, 2048, 4096];
const CODECS: [(AudioCodecPreference, &str); 3] = [
    (
        AudioCodecPreference::Auto,
        "自動（Opus 優先・AAC フォールバック）",
    ),
    (AudioCodecPreference::Opus, "Opus 優先"),
    (AudioCodecPreference::Aac, "AAC 優先"),
];
const IN_APP: &str = if cfg!(windows) {
    "アプリ内ログイン (WebView2)"
} else if cfg!(target_os = "macos") {
    "アプリ内ログイン (WKWebView)"
} else {
    "アプリ内ログイン (WebKitGTK)"
};
const PORTS: [u16; 6] = [26538, 26539, 8080, 8765, 9000, 10000];
const DISCORD: [(&str, &str); 3] = [
    ("app", "アプリ名 (Lunar Music)"),
    ("artist", "アーティスト名"),
    ("track", "曲名"),
];
const BROWSERS: [&str; 6] = ["firefox", "chromium", "chrome", "brave", "vivaldi", "edge"];
const SEGMENTS: [(&str, &str); 6] = [
    ("music_offtopic", "非音楽パート"),
    ("sponsor", "スポンサー"),
    ("intro", "イントロ"),
    ("outro", "アウトロ"),
    ("selfpromo", "自己宣伝"),
    ("interaction", "登録依頼"),
];
const ACCENT: [u8; 3] = [167, 139, 250];

/// What the page shows besides the settings themselves.
#[derive(Default)]
pub struct Around {
    pub devices: Vec<String>,
    pub cache: String,
    pub browser: usize,
    pub cookie_file: String,
    pub login: String,
    /// Whether the other ways to sign in are shown.
    pub login_more: bool,
    /// Whether the system opens the app after signing in to it.
    pub autostart: bool,
    pub diagnosis: Vec<String>,
    pub discord: String,
    pub update: Option<llm_api::UpdateState>,
    pub phone_on: bool,
    /// The phones that were met, and whether they are here now.
    pub phones: Vec<(String, bool)>,
    /// What went wrong with Last.fm, and whether the browser was asked.
    pub lastfm: String,
    pub lastfm_waits: bool,
    /// A short answer beside one line: its id, the words, whether something failed.
    pub note: (String, String, bool),
}

struct Line {
    kind: &'static str,
    label: String,
    gap: f32,
    cells: Vec<SetCell>,
}

fn cell(kind: &str, id: &str, text: &str) -> SetCell {
    SetCell {
        kind: kind.into(),
        id: id.into(),
        text: text.into(),
        ..Default::default()
    }
}
fn chip(id: &str, text: &str, on: bool) -> SetCell {
    SetCell {
        on,
        ..cell("chip", id, text)
    }
}
fn line(label: &str, cells: Vec<SetCell>) -> Line {
    Line {
        kind: "row",
        label: label.into(),
        gap: 14.,
        cells,
    }
}
fn toggle(id: &str, label: &str, on: bool) -> Line {
    line(label, vec![chip(id, if on { "有効" } else { "無効" }, on)])
}
/// Smallest value, largest value and step of a slider.
fn limits(id: &str) -> (f32, f32, f32) {
    match id {
        "fade" => (0., 3., 0.5),
        "cross" => (0., 12., 1.),
        "viz-strength" => (0.2, 1.4, 0.05),
        "viz-sense" => (0.5, 2.5, 0.05),
        "viz-speed" => (0., 100., 1.),
        "viz-contrast" => (0.8, 1.8, 0.05),
        "viz-ceiling" => (0.5, 3., 0.05),
        "viz-height" => (0.1, 0.45, 0.01),
        "viz-width" => (0.3, 1., 0.02),
        "opacity" => (25., 100., 5.),
        "blur" => (0., 200., 10.),
        "blur-opacity" => (0., 100., 10.),
        "lyrics-size" => (12., 22., 1.),
        _ => (-12., 12., 1.),
    }
}
fn slider(id: &str, label: &str, v: f32, text: String) -> Line {
    let (lo, hi, _) = limits(id);
    line(
        label,
        vec![
            SetCell {
                at: ((v - lo) / (hi - lo)).clamp(0., 1.),
                ..cell("range", id, "")
            },
            cell("value", "", &text),
        ],
    )
}
fn select(id: &str, text: &str, w: f32) -> SetCell {
    SetCell {
        w,
        ..cell("select", id, text)
    }
}
fn field(kind: &str, id: &str, text: &str, hint: &str, secret: bool) -> SetCell {
    SetCell {
        hint: hint.into(),
        on: secret,
        ..cell(kind, id, text)
    }
}
fn percent(v: f32) -> String {
    format!("{}%", (v * 100.).round())
}
fn paint(c: [u8; 3]) -> Color {
    Color::from_rgb_u8(c[0], c[1], c[2])
}
pub fn hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
fn hex_text(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}
fn cache_label(mb: u64) -> String {
    if mb >= 1024 && mb % 1024 == 0 {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}

fn port_label(p: u16) -> String {
    if p == PORTS[0] {
        format!("{p}（Pear互換・既定）")
    } else {
        p.to_string()
    }
}

/// Thirty colours in rows of six.
fn swatches() -> Vec<[u8; 3]> {
    (0..30)
        .map(|i| {
            viz::to_rgb(
                (i % 12) as f32 * 30.,
                [0.75, 0.55, 0.9][i / 12],
                [0.62, 0.5, 0.78][i / 12],
            )
        })
        .collect()
}

/// A part of the page, with a line under its name that says what is in it.
struct Group {
    title: &'static str,
    note: &'static str,
    lines: Vec<Line>,
}

/// Over the lines of a group that belong together.
fn head(text: &str) -> Line {
    Line {
        kind: "head",
        ..line(text, vec![])
    }
}
fn note(text: &str) -> Line {
    Line {
        kind: "note",
        ..line(text, vec![])
    }
}
fn block(label: &str, cells: Vec<SetCell>) -> Line {
    Line {
        kind: "block",
        ..line(label, cells)
    }
}

fn login_lines(a: &Around) -> Vec<Line> {
    let signed_in = a.login.starts_with("認証済み");
    let waits = a.login.starts_with("ログイン完了後");
    // Where the cookies came from is told further down.
    let state = if signed_in {
        let who = a.login.split(" [").next().unwrap_or_default();
        who.replacen("認証済み", "ログイン済み", 1)
    } else if a.login.is_empty() {
        "未ログイン".into()
    } else {
        a.login.clone()
    };
    let mut lines = vec![block(
        "ログイン状態",
        vec![SetCell {
            hint: "ログアウト".into(),
            ..cell("", if signed_in { "logout" } else { "" }, &state)
        }],
    )];
    if !signed_in {
        let mut ways = vec![chip("open-login", "ログイン", true)];
        if waits {
            ways.push(chip("sync-login", "Cookie を同期", false));
        }
        lines.push(line("YouTube Musicのライブラリや高評価を使えます", ways));
    }
    lines.push(line(
        "ほかのログイン方法・詳しい情報",
        vec![chip(
            "login-more",
            if a.login_more { "閉じる" } else { "表示" },
            a.login_more,
        )],
    ));
    if !a.login_more {
        return lines;
    }
    let diagnosis = if a.diagnosis.is_empty() {
        vec![cell("", "", "Cookie なし")]
    } else {
        a.diagnosis.iter().map(|d| cell("", "", d)).collect()
    };
    let mut window = vec![];
    if signed_in {
        window.push(chip("open-login", "ログイン画面を開く", false));
    }
    if !waits {
        window.push(chip("sync-login", "Cookie を同期", false));
    }
    lines.extend([
        head("ほかのログイン方法"),
        line(
            "ブラウザから自動読込",
            vec![
                select("browser", BROWSERS[a.browser], 148.),
                chip("import-browser", "読込", false),
            ],
        ),
        line(
            "cookies.txt ファイル",
            vec![
                field(
                    "pill",
                    "cookie-file",
                    &a.cookie_file,
                    "/path/to/cookies.txt",
                    false,
                ),
                chip("import-file", "読込", false),
            ],
        ),
        line(
            "Cookie ヘッダー貼付",
            vec![
                field(
                    "pill",
                    "cookie-header",
                    "",
                    "SAPISID=...; __Secure-1PSID=...",
                    true,
                ),
                chip("import-header", "適用", false),
            ],
        ),
    ]);
    if !window.is_empty() {
        lines.push(line(IN_APP, window));
    }
    lines.push(head("詳しい情報"));
    if signed_in {
        lines.push(block("認証状態", vec![cell("", "", &a.login)]));
    }
    lines.push(block("Cookie 診断 (値は非表示)", diagnosis));
    lines
}

/// Songs that are passed over: those made with AI, and artists chosen by hand.
fn pass_lines(st: &AppSettings) -> Vec<Line> {
    let ai = |id: &str, text: &str, on: AiSongs| chip(id, text, st.ai_songs == on);
    let mut l = vec![
        head("流さない曲"),
        line(
            "AI生成の曲",
            vec![
                ai("ai:pass", "自動では流さない", AiSongs::Pass),
                ai("ai:hide", "隠す", AiSongs::Hide),
                ai("ai:play", "何もしない", AiSongs::Play),
            ],
        ),
        note(match st.ai_songs {
            AiSongs::Pass => {
                "ラジオと、キューの最後に続く曲から外します。自分で選んだ曲はそのまま流れます。"
            }
            AiSongs::Hide => "ラジオや続きの曲から外し、ホームと検索の一覧にも出しません。",
            AiSongs::Play => "AI生成の曲も、ほかの曲と同じように流れます。",
        }),
    ];
    if st.passed_artists.is_empty() {
        l.push(line(
            "流さないアーティスト",
            vec![cell("text", "", "曲の「…」メニューから選べます")],
        ));
    }
    for (i, some) in st.passed_artists.chunks(3).enumerate() {
        let one = |(n, name): (usize, &String)| {
            let mut short: String = name.chars().take(16).collect();
            if short.len() < name.len() {
                short.push('…');
            }
            cell(
                "button",
                &format!("unpass:{}", i * 3 + n),
                &format!("{short}　×"),
            )
        };
        l.push(line(
            if i == 0 {
                "流さないアーティスト"
            } else {
                ""
            },
            some.iter().enumerate().map(one).collect(),
        ));
    }
    if !st.kept_songs.is_empty() {
        l.push(line(
            "キューに戻した曲",
            vec![
                cell(
                    "text",
                    "",
                    &format!("{}曲は、いつも流します", st.kept_songs.len()),
                ),
                cell("button", "unkeep", "取り消す"),
            ],
        ));
    }
    l
}

fn play_lines(st: &AppSettings) -> Vec<Line> {
    let mut l = vec![
        head("続きと速さ"),
        toggle(
            "go-on",
            "キューの最後で似た曲を続けて再生",
            st.auto_continue,
        ),
        toggle("resume", "前回の再生状況を復元", st.resume_playback),
        line(
            "再生速度（既定）",
            SPEEDS
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    chip(
                        &format!("speed:{i}"),
                        &format!("{v}x"),
                        (st.playback_speed - v).abs() < 0.001,
                    )
                })
                .collect(),
        ),
    ];
    l.extend(pass_lines(st));
    l.extend(vec![
        head("曲のつなぎ"),
        slider(
            "cross",
            "クロスフェード",
            st.crossfade_secs as f32,
            if st.crossfade_secs > 0 {
                format!("{}秒", st.crossfade_secs)
            } else {
                "オフ".into()
            },
        ),
        slider(
            "fade",
            "フェードイン",
            st.fade_in_sec,
            format!("{}秒", st.fade_in_sec),
        ),
        toggle("silence", "無音をスキップ", st.skip_silence),
        head("ミュージックビデオ"),
        toggle(
            "songs-only",
            "曲のみにする（ミュージックビデオを使わない）",
            st.songs_only,
        ),
        line(
            "最初に再生するもの",
            vec![
                chip("first:song", "曲", !st.video_first),
                chip("first:video", "映像", st.video_first),
            ],
        ),
        line("映像の画質", {
            let lines = [0, 1080, 720, 480, 360];
            let one = |n: u32| {
                let name = match n {
                    0 => "自動".into(),
                    n => format!("{n}p"),
                };
                chip(&format!("video-lines:{n}"), &name, st.video_lines == n)
            };
            lines.map(one).into()
        }),
        line(
            "映像のなめらかさ",
            vec![
                chip("video-fps:60", "60fpsまで", st.video_fps > 30),
                chip("video-fps:30", "30fpsまで", st.video_fps <= 30),
            ],
        ),
        note("自動は、映像を出す大きさに合う画質を選びます。画質を決めると、小さく出すときも同じ画質になり、通信量と負荷が増えることがあります。その画質がない映像では、近いものを使います。"),
        head("通知"),
        toggle("toast", "曲切り替え通知", st.toast_enabled),
        toggle("next-up", "次の曲を通知", st.notify_next_up),
        toggle("os-note", "曲切り替え時にOS通知", st.notify_on_track_change),
    ]);
    l
}

fn sound_lines(st: &AppSettings, a: &Around) -> Vec<Line> {
    let mut device = select(
        "device",
        if st.audio_output_device.is_empty() {
            "システム既定"
        } else {
            &st.audio_output_device
        },
        0.,
    );
    let missing = !st.audio_output_device.is_empty()
        && !a.devices.is_empty()
        && !a.devices.contains(&st.audio_output_device);
    if missing {
        device.text = format!("{}（未接続）", st.audio_output_device).into();
    }
    let codec = CODECS.iter().find(|c| c.0 == st.preferred_codec);
    let mut lines = vec![
        head("音質と音量"),
        Line {
            gap: 8.,
            ..line(
                "出力デバイス",
                vec![device, cell("button", "devices", "更新")],
            )
        },
        line(
            "優先コーデック",
            vec![select("codec", codec.map_or("", |c| c.1), 320.)],
        ),
        line("再生エンジン", vec![chip("", "Rust Native", true)]),
        toggle(
            "loudness",
            "音量を均一化（ラウドネス正規化）",
            st.loudness_normalize,
        ),
        toggle("limiter", "リミッター", st.limiter_enabled),
        head("イコライザー"),
        toggle("eq", "イコライザー", st.eq_enabled),
        line(
            "プリセット",
            EQ.iter()
                .enumerate()
                .map(|(i, p)| {
                    chip(
                        &format!("eq-preset:{i}"),
                        p.0,
                        st.eq_enabled && st.eq_gains_db == p.1,
                    )
                })
                .collect(),
        ),
    ];
    for (i, f) in ["60 Hz", "230 Hz", "910 Hz", "3.4 kHz", "10 kHz"]
        .iter()
        .enumerate()
    {
        lines.push(slider(
            &format!("eq-gain:{i}"),
            f,
            st.eq_gains_db[i],
            format!("{} dB", st.eq_gains_db[i]),
        ));
    }
    lines.push(slider(
        "preamp",
        "プリエンプ",
        st.preamp_db,
        format!("{} dB", st.preamp_db),
    ));
    lines
}

fn look_lines(st: &AppSettings) -> Vec<Line> {
    let theme = |m: ThemeMode, i: usize, t: &str| chip(&format!("theme:{i}"), t, st.theme == m);
    let opacity = (st.window_opacity * 100.).round();
    vec![
        head("色"),
        line(
            "テーマ",
            vec![
                theme(ThemeMode::Dark, 0, "ダーク"),
                theme(ThemeMode::Light, 1, "ライト"),
                theme(ThemeMode::System, 2, "自動（OS連動）"),
            ],
        ),
        line(
            "アクセントカラー（手動）",
            vec![
                SetCell {
                    color: paint(hex(&st.accent_color).unwrap_or(ACCENT)),
                    ..cell("color", "accent", "")
                },
                chip("accent-auto", "自動に戻す", false),
            ],
        ),
        head("透過・ぼかし・動き"),
        slider(
            "opacity",
            "ウィンドウの不透明度（透過）",
            opacity,
            if opacity >= 100. {
                "100%（不透明）".into()
            } else {
                format!("{opacity}%")
            },
        ),
        slider(
            "blur",
            "ぼかしの強さ",
            st.blur_strength as f32,
            if st.blur_strength == 0 {
                "なし".into()
            } else {
                format!("{}%", st.blur_strength)
            },
        ),
        slider(
            "blur-opacity",
            "ぼかしの不透明度",
            st.blur_opacity as f32,
            if st.blur_opacity == 0 {
                "透明".into()
            } else {
                format!("{}%", st.blur_opacity)
            },
        ),
        toggle("still", "視差を減らす", st.reduce_motion),
        head("起動とサイドバー"),
        line(
            "起動時の画面",
            vec![
                chip("start:home", "ホーム", st.start_view != "player"),
                chip("start:player", "プレイヤー", st.start_view == "player"),
            ],
        ),
        toggle("splash", "スプラッシュアニメーションを表示", st.show_splash),
        toggle("moon", "月齢表示（サイドバー）", st.show_moon_phase),
    ]
}

fn player_lines(st: &AppSettings) -> Vec<Line> {
    vec![
        head("歌詞"),
        slider(
            "lyrics-size",
            "歌詞のフォントサイズ",
            st.lyrics_font_size as f32,
            format!("{}px", st.lyrics_font_size),
        ),
        toggle(
            "follow",
            "歌詞を自動で追従スクロール",
            st.lyrics_auto_scroll,
        ),
        head("再生画面"),
        toggle(
            "clock",
            "時計表示（拡大プレイヤー／シアター）",
            st.show_ambient_clock,
        ),
        toggle(
            "expand",
            "拡大プレイヤーの操作を三点メニューに畳まない",
            st.expand_player_actions,
        ),
        toggle(
            "unofficial",
            "「Unofficial client」表記",
            st.show_unofficial_note,
        ),
    ]
}

fn viz_lines(st: &AppSettings) -> Vec<Line> {
    let colour = |m: VizColorMode, i: usize, t: &str| {
        chip(&format!("viz-color:{i}"), t, st.viz_color_mode == m)
    };
    vec![
        toggle("viz", "ビジュアライザー", st.visualizer_enabled),
        line(
            "プリセット",
            VIZ.iter()
                .map(|p| chip(&format!("viz-preset:{}", p.0), p.1, st.viz_preset == p.0))
                .collect(),
        ),
        line(
            "カラー",
            vec![
                colour(VizColorMode::Accent, 0, "アクセント"),
                colour(VizColorMode::Gaming, 1, "ゲーミング"),
                colour(VizColorMode::Custom, 2, "カスタム"),
                SetCell {
                    color: paint(st.viz_custom_color),
                    ..cell("color", "viz-custom", "")
                },
            ],
        ),
        line(
            "表示方式",
            vec![
                chip("viz-style:0", "バー", st.viz_style == VizStyle::Bars),
                chip("viz-style:1", "波", st.viz_style == VizStyle::Wave),
            ],
        ),
        slider(
            "viz-strength",
            "強さ",
            st.viz_intensity,
            percent(st.viz_intensity),
        ),
        slider(
            "viz-sense",
            "感度",
            st.viz_sensitivity,
            percent(st.viz_sensitivity),
        ),
        slider(
            "viz-speed",
            "応答スピード",
            st.viz_response,
            format!("{}%", st.viz_response.round()),
        ),
        slider(
            "viz-contrast",
            "コントラスト",
            st.viz_contrast,
            percent(st.viz_contrast),
        ),
        slider(
            "viz-ceiling",
            "上限",
            st.viz_ceiling,
            percent(st.viz_ceiling),
        ),
        slider(
            "viz-height",
            "バーの高さ",
            st.viz_bar_height,
            percent(st.viz_bar_height),
        ),
        slider(
            "viz-width",
            "バーの太さ",
            st.viz_bar_width,
            percent(st.viz_bar_width),
        ),
        line(
            "バンド数",
            [64, 32, 16]
                .iter()
                .map(|n| {
                    chip(
                        &format!("viz-count:{n}"),
                        &format!("{n}本"),
                        st.viz_bar_count == *n,
                    )
                })
                .collect(),
        ),
    ]
}

fn use_lines(st: &AppSettings, a: &Around) -> Vec<Line> {
    vec![
        head("キー操作"),
        toggle(
            "media-keys",
            "メディアキー（アプリ外でも有効）",
            st.media_keys,
        ),
        line(
            "キーボードショートカット",
            vec![chip("keys", "一覧を表示", false)],
        ),
        head("自動起動とトレイ"),
        toggle("autostart", "PCの起動時に自動で起動", a.autostart),
        toggle(
            "tray",
            "システムトレイにアイコンを表示",
            st.show_tray_icon,
        ),
        toggle(
            "into-tray",
            "ウィンドウを閉じたときにトレイに格納",
            st.close_to_tray,
        ),
        head("軽さ"),
        toggle(
            "flat",
            "軽量モード（ゲーム・省電力向け）",
            st.lightweight_mode,
        ),
        note("ぼかし効果・背景演出・ビジュアライザーをオフにして描画負荷を大幅に下げます。ゲーム中など描画が重いときに有効にしてください。"),
    ]
}

fn kept_lines(st: &AppSettings, a: &Around) -> Vec<Line> {
    vec![
        head("ダウンロード"),
        line(
            "ダウンロード先",
            vec![
                cell(
                    "text",
                    "",
                    if st.download_dir.is_empty() {
                        "ミュージック / LunarMusic（既定）"
                    } else {
                        &st.download_dir
                    },
                ),
                chip("download-dir", "フォルダを選択", false),
            ],
        ),
        head("音声キャッシュ"),
        line(
            "キャッシュ使用量",
            vec![cell(
                "big",
                "",
                if a.cache.is_empty() {
                    "確認中…"
                } else {
                    &a.cache
                },
            )],
        ),
        line(
            "キャッシュ上限",
            vec![select(
                "cache-max",
                &cache_label(st.audio_cache_max_mb),
                320.,
            )],
        ),
        line(
            "音声キャッシュ",
            vec![cell("button", "cache-clear", "キャッシュをクリア")],
        ),
    ]
}

fn private_lines(st: &AppSettings) -> Vec<Line> {
    vec![
        toggle(
            "history",
            "再生をYouTube Music履歴に記録",
            st.ytm_history_sync,
        ),
        toggle("searches", "検索履歴を保存", st.record_search_history),
        toggle(
            "recent-plays",
            "検索候補に最近再生した曲を表示",
            st.show_recent_plays,
        ),
    ]
}

fn outside_lines(st: &AppSettings, a: &Around) -> Vec<Line> {
    let connected = !st.lastfm_session_key.is_empty();
    let words = match (connected, a.lastfm.is_empty(), a.lastfm_waits) {
        (true, ..) if st.lastfm_username.is_empty() => "接続済み".to_string(),
        (true, ..) => format!("接続済み: {}", st.lastfm_username),
        (_, false, _) => a.lastfm.clone(),
        (_, _, true) => "ブラウザで承認後「認証を完了」を押してください".into(),
        _ => "未接続".into(),
    };
    let mut lastfm = vec![cell(
        if connected || words == "未接続" {
            "value"
        } else {
            "text"
        },
        "",
        &words,
    )];
    if connected {
        lastfm.push(chip("lastfm-leave", "切断", false));
    } else {
        lastfm.push(chip("lastfm-start", "認証を開始", false));
        if a.lastfm_waits {
            lastfm.push(chip("lastfm-finish", "認証を完了", true));
        }
    }
    vec![
        Line {
            kind: "hint",
            ..line(
                "各機能を有効にした場合のみ外部サーバーと通信します（初期値はすべてオフ）。",
                vec![],
            )
        },
        head("SponsorBlock"),
        toggle(
            "sponsor",
            "SponsorBlock（非音楽・スポンサー区間を自動スキップ）",
            st.sponsor_block_enabled,
        ),
        Line {
            gap: 0.,
            ..line(
                "スキップ対象カテゴリ",
                SEGMENTS
                    .iter()
                    .map(|c| {
                        chip(
                            &format!("segment:{}", c.0),
                            c.1,
                            st.sponsor_block_categories.iter().any(|s| s == c.0),
                        )
                    })
                    .collect(),
            )
        },
        head("Last.fm"),
        toggle(
            "lastfm",
            "Last.fm Scrobbler（再生履歴をLast.fmへ送信）",
            st.lastfm_enabled,
        ),
        line(
            "Last.fm API Key",
            vec![field(
                "field",
                "lastfm-key",
                &st.lastfm_api_key,
                "Last.fm API Key",
                false,
            )],
        ),
        line(
            "Last.fm Shared Secret",
            vec![field(
                "field",
                "lastfm-secret",
                &st.lastfm_api_secret,
                "Shared Secret",
                true,
            )],
        ),
        line("Last.fm アカウント連携", lastfm),
        head("Discord"),
        toggle("discord", "Discordのステータスに表示", st.discord_presence),
        line(
            "Discord Client ID",
            vec![field(
                "field",
                "discord-id",
                &st.discord_client_id,
                "DiscordアプリのClient ID（数字）",
                false,
            )],
        ),
        block(
            "Discord 接続状態",
            vec![cell(
                "",
                "",
                if a.discord.is_empty() {
                    "無効"
                } else {
                    &a.discord
                },
            )],
        ),
        line(
            "Discordの表示テキスト",
            vec![select(
                "discord-text",
                DISCORD
                    .iter()
                    .find(|d| d.0 == st.discord_status_display)
                    .unwrap_or(&DISCORD[0])
                    .1,
                320.,
            )],
        ),
        toggle(
            "discord-pause",
            "一時停止中はDiscord表示を隠す",
            st.discord_hide_when_paused,
        ),
        toggle(
            "discord-buttons",
            "Discordに「YouTube Musicで聴く」ボタンを表示",
            st.discord_show_buttons,
        ),
        head("ほかのアプリからの操作"),
        toggle(
            "api",
            "APIサーバー（127.0.0.1 / Pear互換 /api/v1）",
            st.api_enabled,
        ),
        line(
            "APIポート",
            vec![select("api-port", &port_label(st.api_port), 320.)],
        ),
        line(
            "APIトークン（任意）",
            vec![field(
                "field",
                "api-token",
                &st.api_token,
                "空欄で認証なし（Pear互換）",
                true,
            )],
        ),
    ]
}

/// The phones that may steer this computer.
fn phone_lines(a: &Around) -> Vec<Line> {
    let mut lines = vec![toggle("phone", "スマホからの操作", a.phone_on)];
    if a.phone_on {
        lines.extend(a.phones.iter().enumerate().map(|(i, (name, here))| {
            let state = if *here { "接続中" } else { "登録済み" };
            let forget = format!("phone-forget:{i}");
            line(
                name,
                vec![cell("value", "", state), chip(&forget, "登録を外す", false)],
            )
        }));
    }
    let label = if a.phones.is_empty() {
        "スマホとつなぐ"
    } else {
        "別のスマホ"
    };
    lines.push(line(
        label,
        vec![cell("button", "phone-meet", "QRコードを表示")],
    ));
    lines.push(note(
        "受け取るのは再生の操作だけです。ファイルやログイン情報は渡しません。",
    ));
    lines
}

fn about_lines(st: &AppSettings, a: &Around) -> Vec<Line> {
    let (words, fetch) = crate::outside::update_words(&a.update);
    let mut update_line = vec![
        cell(
            if words.chars().count() > 8 {
                "text"
            } else {
                "value"
            },
            "",
            &words,
        ),
        chip("update-check", "今すぐ確認", false),
    ];
    match a.update.as_ref().map(|u| u.status) {
        Some(UpdateStatus::Available) if crate::update::possible() => {
            update_line.push(chip("update-get", "更新をダウンロード", true));
            update_line.push(chip("update-open", "変更点を見る", false));
        }
        Some(UpdateStatus::Downloaded) => {
            update_line.push(chip("update-restart", "再起動してインストール", true))
        }
        _ if fetch => update_line.push(chip("update-open", "GitHub Releases を開く", false)),
        _ => {}
    }
    let mut lines = vec![
        head("バージョンと更新"),
        line(
            "現在のバージョン",
            vec![cell("value", "", &format!("v{}", crate::outside::VERSION))],
        ),
        toggle("auto-update", "更新を自動確認", st.auto_check_updates),
        line("アップデート確認", update_line),
    ];
    if let Some(steps) = crate::update::by_hand() {
        lines.push(note(steps));
    }
    lines.extend([
        head("設定のバックアップ"),
        Line {
            gap: 8.,
            ..line(
                "設定のバックアップ（JSON）",
                vec![
                    cell("button", "export", "設定をエクスポート"),
                    cell("button", "import", "設定をインポート"),
                ],
            )
        },
        head("ライセンス"),
        note("YouTube Musicの非公式クライアントです。GoogleおよびYouTubeとは関係ありません。"),
        Line {
            gap: 6.,
            ..line(
                "このアプリは GPL-3.0 で配布しています。自作のソースコードは MIT License です。",
                vec![
                    chip("license", "全文を表示", false),
                    chip("parts", "使っている部品", false),
                    chip("source", "ソースコードを開く", false),
                ],
            )
        },
        Line {
            kind: "note",
            ..line(
                "画面は Slint で作っています（https://slint.dev/ 、GPL-3.0 で利用）。",
                vec![],
            )
        },
    ]);
    lines
}

fn page(st: &AppSettings, a: &Around) -> Vec<Group> {
    let group = |title, note, lines| Group { title, note, lines };
    let mut all = vec![
        group(
            "YouTube Music ログイン",
            "ライブラリ、高評価、おすすめ",
            login_lines(a),
        ),
        group(
            "再生",
            "続けて再生、曲のつなぎ、速度、ミュージックビデオ、通知",
            play_lines(st),
        ),
        group(
            "音質・イコライザー",
            "出力デバイス、コーデック、音量、イコライザー",
            sound_lines(st, a),
        ),
        group(
            "見た目",
            "テーマ、色、透過、ぼかし、起動画面",
            look_lines(st),
        ),
        group(
            "再生画面・歌詞",
            "歌詞の大きさ、時計、ボタンの並び、表記",
            player_lines(st),
        ),
        group("ビジュアライザー", "形、色、動き", viz_lines(st)),
        group(
            "操作・動作",
            "メディアキー、ショートカット、自動起動、トレイ、軽量モード",
            use_lines(st, a),
        ),
        group(
            "ダウンロード・キャッシュ",
            "保存先、使っている容量",
            kept_lines(st, a),
        ),
        group("履歴・プライバシー", "再生と検索の記録", private_lines(st)),
        group(
            "外部連携（オプトイン）",
            "SponsorBlock、Last.fm、Discord、APIサーバー",
            outside_lines(st, a),
        ),
        group("スマホとPC", "スマホから再生を操作", phone_lines(a)),
        group(
            "このアプリについて",
            "バージョン、更新、設定のバックアップ、ライセンス",
            about_lines(st, a),
        ),
    ];
    let (id, words, failed) = &a.note;
    if !words.is_empty() {
        for l in all.iter_mut().flat_map(|g| &mut g.lines) {
            if l.cells.iter().any(|c| c.id == id.as_str()) {
                l.cells.push(SetCell {
                    on: *failed,
                    ..cell("note", "", words)
                });
            }
        }
    }
    all
}

/// Lines of at most `most` letters, cut between words where there are some.
fn cut(words: &str, most: usize) -> Vec<String> {
    let mut out = vec![];
    for line in words.lines() {
        let mut now = String::new();
        for w in line.trim_end().split_inclusive(' ') {
            if !now.is_empty() && now.chars().count() + w.trim_end().chars().count() > most {
                out.push(std::mem::take(&mut now).trim_end().to_string());
            }
            for c in w.chars() {
                if now.chars().count() >= most {
                    out.push(std::mem::take(&mut now));
                }
                now.push(c);
            }
        }
        out.push(now);
    }
    out
}

impl App {
    /// Brings the page up to date. Only what is different is replaced, so that a slider
    /// stays under the pointer while it is dragged.
    pub fn sync_settings(&self) {
        let groups = page(&self.set.borrow(), &self.around.borrow());
        let model = |cells: Vec<SetCell>| ModelRc::new(VecModel::from(cells));
        let made = |l: Line| SetLine {
            kind: l.kind.into(),
            label: l.label.into(),
            gap: l.gap,
            cells: model(l.cells),
        };
        let whole = |g: Group| SetGroup {
            title: g.title.into(),
            note: g.note.into(),
            lines: ModelRc::new(VecModel::from(
                g.lines.into_iter().map(made).collect::<Vec<_>>(),
            )),
        };
        if self.set_groups.row_count() != groups.len() {
            let all = groups.into_iter().map(whole);
            self.set_groups.set_vec(all.collect::<Vec<_>>());
            return;
        }
        for (g, new) in groups.into_iter().enumerate() {
            let Some(old) = self.set_groups.row_data(g) else {
                continue;
            };
            // Lines came or went, such as the other ways to sign in.
            let same = old.lines.row_count() == new.lines.len()
                && old
                    .lines
                    .iter()
                    .zip(&new.lines)
                    .all(|(a, b)| a.label == b.label);
            if !same {
                self.set_groups.set_row_data(g, whole(new));
                continue;
            }
            for (i, l) in new.lines.into_iter().enumerate() {
                let Some(have) = old.lines.row_data(i) else {
                    continue;
                };
                if have.cells.row_count() != l.cells.len() {
                    old.lines.set_row_data(i, made(l));
                    continue;
                }
                for (j, c) in l.cells.into_iter().enumerate() {
                    if have.cells.row_data(j).as_ref() != Some(&c) {
                        have.cells.set_row_data(j, c);
                    }
                }
            }
        }
    }

    pub fn show_settings(self: &Rc<Self>) {
        self.s().set_page_title("設定".into());
        self.s().set_page_loading(false);
        self.around.borrow_mut().autostart = crate::autostart::is_on();
        self.sync_settings();
        self.count_cache();
        self.find_devices();
        self.watch_states();
    }

    pub fn settings_open(&self) -> bool {
        self.s().get_view() == "page" && self.s().get_page_kind() == "settings"
    }

    /// Asked for away from the window: a sound system may take its time.
    fn find_devices(&self) {
        if self.back.engine.is_none() {
            return;
        }
        self.back.rt.spawn_blocking(|| {
            let devices = llm_audio::engine::list_output_devices();
            on_ui(move |app| {
                app.around.borrow_mut().devices = devices;
                app.sync_settings();
            });
        });
    }

    fn count_cache(&self) {
        let max = self.set.borrow().audio_cache_max_mb;
        let stats = self.back.cache.as_ref().map(|c| c.stats());
        let (bytes, n) = stats.map_or((0, 0), |s| (s.total_bytes, s.entries));
        self.around.borrow_mut().cache =
            format!("{:.1} MB / {max} MB（{n} 曲）", bytes as f64 / 1048576.);
        self.sync_settings();
    }

    /// A few words beside a line, gone again after a while unless something failed.
    pub fn set_note(self: &Rc<Self>, id: &str, words: &str, failed: bool) {
        self.around.borrow_mut().note = (id.into(), words.into(), failed);
        self.sync_settings();
        let me = self.clone();
        self.note_timer.stop();
        if !failed && !words.is_empty() {
            self.note_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(2200),
                move || me.set_note("", "", false),
            );
        }
    }

    pub fn change(self: &Rc<Self>, f: impl FnOnce(&mut AppSettings)) {
        f(&mut self.set.borrow_mut());
        self.apply_settings();
        self.sync_settings();
        self.save_soon();
    }

    pub fn save_soon(self: &Rc<Self>) {
        let me = self.clone();
        self.save_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(400),
            move || me.save_settings(),
        );
    }

    pub fn save_settings(&self) {
        self.save_timer.stop();
        if let (Some(store), Some(auth)) = (&self.back.settings, &self.back.auth) {
            if let Err(e) = store.save(&self.set.borrow(), auth) {
                eprintln!("settings: {e}");
            }
        }
    }

    /// How the engine is to sound. In a lounge nothing is left out of a song, or the places
    /// would no longer be the same, and those who came go at the speed of the one who invited.
    pub fn set_dsp(&self) {
        let Some(e) = &self.back.engine else { return };
        let mut to = self.set.borrow().dsp_settings();
        if self.in_lounge() {
            to.skip_silence = false;
            to.playback_speed = self.lounge_speed().unwrap_or(to.playback_speed);
        }
        e.apply_dsp_settings(to);
    }

    /// Makes everything follow the settings.
    pub fn apply_settings(self: &Rc<Self>) {
        let st = self.set.borrow().clone();
        if let Some(e) = &self.back.engine {
            self.set_dsp();
            e.set_fade_in(st.fade_in_sec);
            e.set_preferred_codec(st.preferred_codec);
        }
        let s = self.s();
        s.set_flat(st.lightweight_mode);
        s.set_still(st.reduce_motion || st.lightweight_mode);
        self.show_tools();
        self.sync_outside();
        s.set_win_opacity(if st.window_opacity.is_finite() {
            st.window_opacity.clamp(0.25, 1.)
        } else {
            1.
        });
        s.set_show_moon(st.show_moon_phase);
        s.set_show_note(st.show_unofficial_note);
        s.set_lists_folded(st.sidebar_playlists_collapsed);
        s.set_show_clock(st.show_ambient_clock);
        s.set_lyrics_follow(st.lyrics_auto_scroll);
        s.set_lyrics_size(st.lyrics_font_size as f32);
        *self.viz_look.borrow_mut() = viz::Look {
            sensitivity: st.viz_sensitivity,
            response: st.viz_response / 100.,
            contrast: st.viz_contrast,
            ceiling: st.viz_ceiling,
            height: st.viz_bar_height,
            width: st.viz_bar_width,
            bars: st.viz_bar_count.clamp(8, 128),
            wave: st.viz_style == VizStyle::Wave,
        };
        let light = match st.theme {
            ThemeMode::Light => true,
            ThemeMode::Dark => false,
            ThemeMode::System => self.ui.get_system_light(),
        };
        s.set_light(light);
        let high = (st.viz_bar_height * st.viz_ceiling.max(1.)).min(1.);
        s.set_viz_high(high);
        s.set_viz_top((st.viz_bar_height / high).min(1.));
        s.set_viz_wave(st.viz_style == VizStyle::Wave);
        self.set_accent(self.anim.borrow().accent_now);
        if let Some(c) = hex(&st.accent_color) {
            self.aim_accent(c);
        }
        let back = (
            light,
            st.lightweight_mode,
            st.blur_strength,
            st.blur_opacity,
        );
        let was = self.back_look.replace(back);
        if was != back {
            let me = self.clone();
            // The shadow of the picture belongs to the look too.
            let again = (was.0, was.1) != (back.0, back.1);
            self.resize.start(
                TimerMode::SingleShot,
                Duration::from_millis(40),
                move || {
                    if again {
                        me.redo_art()
                    } else {
                        me.rebuild_backdrop(false)
                    }
                },
            );
        }
        self.animate();
    }

    pub fn set_click(self: &Rc<Self>, id: &str) {
        let (key, arg) = id.split_once(':').unwrap_or((id, ""));
        let n = arg.parse::<usize>().unwrap_or(0);
        match key {
            "eq" => self.change(|s| s.eq_enabled ^= true),
            "eq-preset" => self.change(|s| (s.eq_gains_db, s.eq_enabled) = (EQ[n].1, true)),
            "limiter" => self.change(|s| s.limiter_enabled ^= true),
            "loudness" => self.change(|s| s.loudness_normalize ^= true),
            "silence" => self.change(|s| s.skip_silence ^= true),
            "viz" => self.change(|s| s.visualizer_enabled ^= true),
            "viz-preset" => {
                if let Some(p) = VIZ.iter().find(|p| p.0 == arg) {
                    self.viz.borrow_mut().calm_down();
                    self.change(|s| {
                        s.viz_preset = arg.into();
                        [
                            s.viz_sensitivity,
                            s.viz_response,
                            s.viz_contrast,
                            s.viz_ceiling,
                        ] = p.2;
                    });
                }
            }
            "viz-color" => self.change(|s| {
                s.viz_color_mode = [
                    VizColorMode::Accent,
                    VizColorMode::Gaming,
                    VizColorMode::Custom,
                ][n]
            }),
            "viz-style" => self.change(|s| {
                s.viz_style = if n == 1 {
                    VizStyle::Wave
                } else {
                    VizStyle::Bars
                }
            }),
            "viz-count" => self.change(|s| (s.viz_bar_count, s.viz_preset) = (n, "custom".into())),
            "toast" => self.change(|s| s.toast_enabled ^= true),
            "next-up" => self.change(|s| s.notify_next_up ^= true),
            "go-on" => self.change(|s| s.auto_continue ^= true),
            "ai" => {
                self.change(|s| {
                    s.ai_songs = match arg {
                        "hide" => AiSongs::Hide,
                        "play" => AiSongs::Play,
                        _ => AiSongs::Pass,
                    }
                });
                self.pass_changed(true);
            }
            "unpass" => {
                self.change(|s| {
                    if n < s.passed_artists.len() {
                        s.passed_artists.remove(n);
                    }
                });
                self.pass_changed(true);
            }
            "unkeep" => {
                self.change(|s| s.kept_songs.clear());
                self.pass_changed(true);
            }
            "start" => self.change(|s| s.start_view = arg.into()),
            "songs-only" => {
                self.change(|s| s.songs_only ^= true);
                self.clip_settings();
            }
            "first" => {
                self.change(|s| s.video_first = arg == "video");
                self.clip_settings();
            }
            "video-lines" => {
                self.change(|s| s.video_lines = arg.parse().unwrap_or(0));
                self.fit_video();
            }
            "video-fps" => {
                self.change(|s| s.video_fps = arg.parse().unwrap_or(60));
                self.fit_video();
            }
            "theme" => {
                self.change(|s| s.theme = [ThemeMode::Dark, ThemeMode::Light, ThemeMode::System][n])
            }
            "still" => self.change(|s| s.reduce_motion ^= true),
            "flat" => self.change(|s| s.lightweight_mode ^= true),
            "speed" => self.change(|s| s.playback_speed = SPEEDS[n]),
            "devices" => self.find_devices(),
            "unofficial" => self.change(|s| s.show_unofficial_note ^= true),
            "clock" => self.change(|s| s.show_ambient_clock ^= true),
            "keys" => self.show_keys(),
            "follow" => self.change(|s| s.lyrics_auto_scroll ^= true),
            "accent-auto" => {
                self.change(|s| s.accent_color.clear());
                let jacket = self.jacket.borrow().clone();
                if let Some(c) = jacket.and_then(|j| crate::backdrop::accent(&j)) {
                    self.aim_accent(c);
                }
                self.rebuild_backdrop(true);
            }
            "cache-clear" => {
                let done = self.back.cache.as_ref().map_or(Ok(()), |c| c.clear());
                self.count_cache();
                match done {
                    Ok(()) => self.toast_with(
                        "音声キャッシュをクリアしました",
                        "",
                        "",
                        crate::pages::ToastAction::Settings("ダウンロード・キャッシュ"),
                        4500,
                    ),
                    Err(e) => self.toast_with(
                        "キャッシュのクリアに失敗しました",
                        &e,
                        "",
                        crate::pages::ToastAction::Settings("ダウンロード・キャッシュ"),
                        4500,
                    ),
                }
            }
            "resume" => {
                self.change(|s| s.resume_playback ^= true);
                if !self.set.borrow().resume_playback {
                    if let Some(p) = &self.back.playback {
                        p.clear()
                    }
                }
            }
            "searches" => {
                self.change(|s| s.record_search_history ^= true);
                if !self.set.borrow().record_search_history {
                    self.clear_searches();
                }
            }
            "recent-plays" => self.change(|s| s.show_recent_plays ^= true),
            "sponsor" => self.change(|s| s.sponsor_block_enabled ^= true),
            "segment" => self.change(|s| {
                let on = s.sponsor_block_categories.iter().any(|c| c == arg);
                s.sponsor_block_categories = SEGMENTS
                    .iter()
                    .filter(|c| {
                        if c.0 == arg {
                            !on
                        } else {
                            s.sponsor_block_categories.iter().any(|h| h == c.0)
                        }
                    })
                    .map(|c| c.0.to_string())
                    .collect();
            }),
            "import-browser" => {
                let b = BROWSERS[self.around.borrow().browser];
                self.import_login(crate::login::From::Browser(b.into()));
            }
            // The text arrives when the field is left, which the click did just before.
            "import-file" => {
                let path = self.around.borrow().cookie_file.trim().to_string();
                if !path.is_empty() {
                    self.import_login(crate::login::From::File(path));
                }
            }
            "import-header" => {
                let raw = std::mem::take(&mut *self.cookie_header.borrow_mut());
                if !raw.trim().is_empty() {
                    self.import_login(crate::login::From::Header(raw));
                }
            }
            "splash" => self.change(|s| s.show_splash ^= true),
            "os-note" => self.change(|s| s.notify_on_track_change ^= true),
            "media-keys" => self.change(|s| s.media_keys ^= true),
            "tray" => self.change(|s| s.show_tray_icon ^= true),
            "autostart" => {
                let done = crate::autostart::set(!self.around.borrow().autostart);
                self.around.borrow_mut().autostart = crate::autostart::is_on();
                match done {
                    Ok(()) => self.sync_settings(),
                    Err(e) => self.set_note(id, &format!("変更できませんでした: {e}"), true),
                }
            }
            "into-tray" => self.change(|s| s.close_to_tray ^= true),
            "moon" => {
                self.show_moon();
                self.change(|s| s.show_moon_phase ^= true);
            }
            "phone" => self.switch_phone(),
            "phone-meet" => self.meet_phone(),
            "phone-forget" => self.forget_phone(n),
            "api" => self.change(|s| s.api_enabled ^= true),
            "export" => self.export_settings(),
            "import" => self.import_settings(),
            "history" => self.change(|s| s.ytm_history_sync ^= true),
            "discord" | "discord-pause" | "discord-buttons" => {
                self.change(|s| match key {
                    "discord" => s.discord_presence ^= true,
                    "discord-pause" => s.discord_hide_when_paused ^= true,
                    _ => s.discord_show_buttons ^= true,
                });
                self.watch(1);
            }
            "lastfm" => self.change(|s| s.lastfm_enabled ^= true),
            "lastfm-start" => self.lastfm_start(),
            "lastfm-finish" => self.lastfm_finish(),
            "lastfm-leave" => self.lastfm_leave(),
            "auto-update" => self.change(|s| s.auto_check_updates ^= true),
            "update-check" => self.check_updates(),
            "update-open" => self.open_release(),
            "update-get" => self.update_now(),
            "update-restart" => self.update_restart(),
            "license" => self.show_text(
                "GNU General Public License v3.0",
                include_str!("../../../LICENSE-GPL-3.0"),
            ),
            "parts" => self.show_text(
                "使っている部品のライセンス",
                include_str!("../../../THIRD-PARTY-LICENSES.txt"),
            ),
            "source" => {
                let _ = open::that_detached(concat!(
                    "https://github.com/AYULAR/Lunar-Light-Music/tree/v",
                    env!("CARGO_PKG_VERSION")
                ));
            }
            "expand" => self.change(|s| s.expand_player_actions ^= true),
            "download-dir" => self.pick_download_dir(),
            "open-login" => self.open_login(),
            "login-more" => {
                self.around.borrow_mut().login_more ^= true;
                self.sync_settings();
            }
            "sync-login" => self.sync_window(),
            "logout" => self.logout(),
            _ => {}
        }
    }

    pub fn set_slide(self: &Rc<Self>, id: &str, at: f32) {
        let (lo, hi, step) = limits(id);
        // Rounded so that 0.2 + 3 * 0.05 is stored as 0.35.
        let v = ((((hi - lo) * at / step).round() * step + lo) * 1000.).round() / 1000.;
        let same = {
            let model = page(&self.set.borrow(), &self.around.borrow());
            let now = model
                .iter()
                .flat_map(|g| &g.lines)
                .flat_map(|l| &l.cells)
                .find(|c| c.id == id)
                .map(|c| c.at);
            now.is_some_and(|n| (n - (v - lo) / (hi - lo)).abs() < 1e-4)
        };
        if same {
            return;
        }
        let (key, n) = id
            .split_once(':')
            .map_or((id, 0), |(k, n)| (k, n.parse::<usize>().unwrap_or(0)));
        self.change(|s| {
            if key.starts_with("viz-") {
                s.viz_preset = "custom".into();
            }
            match key {
                "eq-gain" => s.eq_gains_db[n] = v,
                "preamp" => s.preamp_db = v,
                "fade" => s.fade_in_sec = v,
                "cross" => s.crossfade_secs = v as u32,
                "viz-strength" => s.viz_intensity = v,
                "viz-sense" => s.viz_sensitivity = v,
                "viz-speed" => s.viz_response = v,
                "viz-contrast" => s.viz_contrast = v,
                "viz-ceiling" => s.viz_ceiling = v,
                "viz-height" => s.viz_bar_height = v,
                "viz-width" => s.viz_bar_width = v,
                "blur" => s.blur_strength = v as u32,
                "blur-opacity" => s.blur_opacity = v as u32,
                "opacity" => s.window_opacity = v / 100.,
                "lyrics-size" => s.lyrics_font_size = v as u32,
                _ => {}
            }
        });
    }

    pub fn set_text(self: &Rc<Self>, id: &str, text: &str) {
        match id {
            "cookie-file" => self.around.borrow_mut().cookie_file = text.into(),
            // Never put into the page's model, nor kept after it was used.
            "cookie-header" => *self.cookie_header.borrow_mut() = text.into(),
            "discord-id" if !text.trim().bytes().all(|b| b.is_ascii_digit()) => {
                self.set_note(id, "数字のみ入力してください", true)
            }
            "api-token" | "discord-id" | "lastfm-key" | "lastfm-secret" => {
                let mut changed = false;
                self.change(|s| {
                    let place = match id {
                        "api-token" => &mut s.api_token,
                        "discord-id" => &mut s.discord_client_id,
                        "lastfm-key" => &mut s.lastfm_api_key,
                        _ => &mut s.lastfm_api_secret,
                    };
                    changed = place != text.trim();
                    *place = text.trim().into();
                });
                if changed {
                    self.set_note(id, "保存しました", false);
                    self.watch(1);
                }
            }
            _ => {}
        }
    }

    // ---- lists that open ----

    pub fn open_choice(&self, id: &str, x: f32, y: f32, w: f32, h: f32) {
        let s = self.s();
        if s.get_choice_for() == id {
            self.close_choice();
            return;
        }
        if id == "order" {
            // The arrow keys are for the list now, not for the field beside it.
            self.ui.invoke_blur();
        }
        let st = self.set.borrow();
        let a = self.around.borrow();
        let (list, now): (Vec<String>, i32) = match id {
            "codec" => (
                CODECS.iter().map(|c| c.1.into()).collect(),
                CODECS
                    .iter()
                    .position(|c| c.0 == st.preferred_codec)
                    .map_or(-1, |i| i as i32),
            ),
            "cache-max" => (
                CACHE_MB.iter().map(|m| cache_label(*m)).collect(),
                CACHE_MB
                    .iter()
                    .position(|m| *m == st.audio_cache_max_mb)
                    .map_or(-1, |i| i as i32),
            ),
            "browser" => (
                BROWSERS.iter().map(|b| b.to_string()).collect(),
                a.browser as i32,
            ),
            "api-port" => {
                let mut all = PORTS.to_vec();
                if !all.contains(&st.api_port) {
                    all.push(st.api_port);
                }
                (
                    all.iter().map(|p| port_label(*p)).collect(),
                    all.iter()
                        .position(|p| *p == st.api_port)
                        .map_or(-1, |i| i as i32),
                )
            }
            "discord-text" => (
                DISCORD.iter().map(|d| d.1.into()).collect(),
                DISCORD
                    .iter()
                    .position(|d| d.0 == st.discord_status_display)
                    .unwrap_or(0) as i32,
            ),
            "order" => (
                crate::sift::ORDERS.iter().map(|o| o.to_string()).collect(),
                self.sift.borrow().order as i32,
            ),
            "privacy" => (
                crate::lists::PRIVACY.iter().map(|p| p.1.into()).collect(),
                self.lists.borrow().privacy as i32,
            ),
            "device" => {
                let now = if st.audio_output_device.is_empty() {
                    0
                } else {
                    a.devices
                        .iter()
                        .position(|d| *d == st.audio_output_device)
                        .map_or(-1, |i| i as i32 + 1)
                };
                (
                    std::iter::once("システム既定".to_string())
                        .chain(a.devices.iter().cloned())
                        .collect(),
                    now,
                )
            }
            "accent" | "viz-custom" => {
                let c = if id == "accent" {
                    hex(&st.accent_color).unwrap_or(ACCENT)
                } else {
                    st.viz_custom_color
                };
                let all = swatches();
                s.set_choice_hex(hex_text(c).into());
                s.set_choice_swatches(ModelRc::new(VecModel::from(
                    all.iter().map(|c| paint(*c)).collect::<Vec<_>>(),
                )));
                (
                    vec![],
                    all.iter().position(|s| *s == c).map_or(-1, |i| i as i32),
                )
            }
            _ => return,
        };
        s.set_choices(ModelRc::new(VecModel::from(
            list.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
        if !matches!(id, "accent" | "viz-custom") {
            s.set_choice_swatches(ModelRc::default());
        }
        s.set_choice_now(now);
        s.set_choice_at(now);
        s.set_choice_x(x);
        s.set_choice_y(y);
        s.set_choice_w(w);
        s.set_choice_h(h);
        s.set_choice_for(id.into());
    }

    pub fn close_choice(&self) {
        self.s().set_choice_for("".into());
    }

    /// Up, down and enter while a list is open.
    pub fn move_choice(&self, by: i32) {
        let s = self.s();
        let n = s.get_choices().row_count() as i32;
        if n > 0 {
            s.set_choice_at((s.get_choice_at() + by).clamp(0, n - 1));
        }
    }

    pub fn pick_choice(self: &Rc<Self>, i: usize) {
        let id = self.s().get_choice_for().to_string();
        match id.as_str() {
            "accent" | "viz-custom" => {
                self.take_colour(&id, swatches()[i.min(29)]);
                self.s().set_choice_now(i as i32);
                return;
            }
            "privacy" => self.set_privacy(i),
            "order" => self.sift_by(None, Some(i)),
            "api-port" => {
                if let Some(p) = PORTS.get(i) {
                    self.change(|s| s.api_port = *p)
                }
            }
            "discord-text" => {
                self.change(|s| s.discord_status_display = DISCORD[i].0.into());
                self.watch(1);
            }
            "codec" => self.change(|s| s.preferred_codec = CODECS[i].0),
            "browser" => {
                self.around.borrow_mut().browser = i;
                self.sync_settings();
            }
            "cache-max" => {
                self.change(|s| s.audio_cache_max_mb = CACHE_MB[i]);
                if let Some(c) = &self.back.cache {
                    c.set_max_bytes(CACHE_MB[i] << 20)
                }
                self.count_cache();
            }
            "device" => {
                let name = if i == 0 {
                    String::new()
                } else {
                    self.around
                        .borrow()
                        .devices
                        .get(i - 1)
                        .cloned()
                        .unwrap_or_default()
                };
                let back = self.back.clone();
                self.back.rt.spawn_blocking(move || {
                    let Some(e) = &back.engine else { return };
                    let done = e.set_output_device((!name.is_empty()).then(|| name.clone()));
                    on_ui(move |app| match done {
                        Ok(()) => {
                            app.change(|s| s.audio_output_device = name);
                            app.set_note("device", "変更しました", false);
                        }
                        Err(e) => app.set_note("device", &e, true),
                    });
                });
            }
            _ => {}
        }
        self.close_choice();
    }

    pub fn pick_hex(self: &Rc<Self>, text: &str) {
        let id = self.s().get_choice_for().to_string();
        if let Some(c) = hex(text) {
            self.take_colour(&id, c);
        }
    }

    fn take_colour(self: &Rc<Self>, id: &str, c: [u8; 3]) {
        let text = hex_text(c);
        self.s().set_choice_hex(text.as_str().into());
        if id == "accent" {
            self.change(|s| s.accent_color = text);
        } else if id == "viz-custom" {
            self.change(|s| (s.viz_color_mode, s.viz_custom_color) = (VizColorMode::Custom, c));
        }
    }

    /// Shows a question over the window as it looks now, blurred.
    pub fn open_modal(&self, name: &str) {
        let s = self.s();
        if !s.get_modal().is_empty() {
            // From one question to the next what lies behind stays.
            s.set_modal(name.into());
            return;
        }
        let (_, flat, blur, opacity) = self.back_look.get();
        let shot = (!flat && blur > 0 && opacity > 0)
            .then(|| {
                slint::ComponentHandle::window(&self.ui)
                    .take_snapshot()
                    .ok()
            })
            .flatten();
        s.set_modal_back(
            shot.map(|p| {
                slint::Image::from_rgba8(crate::backdrop::blurred(
                    &p,
                    6. * self.scale() * blur as f32 / 100.,
                ))
            })
            .unwrap_or_default(),
        );
        s.set_modal_back_t(opacity as f32 / 100.);
        s.set_modal(name.into());
    }

    /// Shows a long text, such as a license.
    pub fn show_text(&self, title: &str, words: &str) {
        self.s().set_modal_title(title.into());
        self.s().set_text_lines(ModelRc::new(VecModel::from(
            cut(words, 104)
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        )));
        self.open_modal("text");
    }

    // ---- keys ----

    pub fn show_keys(&self) {
        let st = self.set.borrow();
        let words = |l: &[&str]| {
            ModelRc::new(VecModel::from(
                l.iter().map(|k| SharedString::from(*k)).collect::<Vec<_>>(),
            ))
        };
        let mut list: Vec<KeyLine> = KEY_ACTION_DEFS
            .iter()
            .map(|a| {
                let keys: Vec<String> = effective_key_bindings(&st.key_bindings, a.id)
                    .iter()
                    .map(|k| display_key_label(k))
                    .collect();
                KeyLine {
                    label: a.label.into(),
                    keys: words(&keys.iter().map(String::as_str).collect::<Vec<_>>()),
                    ..Default::default()
                }
            })
            .collect();
        for (label, keys, note) in [
            ("検索にフォーカス（固定）", &["Ctrl/⌘ K"][..], ""),
            ("戻る／進む", &["Alt ←", "Alt →"][..], ""),
            ("マウスサイドボタン", &[][..], "戻る／進む"),
            ("閉じる", &["Esc"][..], ""),
        ] {
            list.push(KeyLine {
                label: label.into(),
                keys: words(keys),
                note: note.into(),
                ..Default::default()
            });
        }
        // A line without key caps is a little lower.
        let mut y = 0.;
        for l in &mut list {
            (l.y, l.h) = (y, if l.keys.row_count() == 0 { 33. } else { 37. });
            y += l.h;
        }
        self.s().set_keys_tall(y);
        self.s().set_keys(ModelRc::new(VecModel::from(list)));
        self.open_modal("keys");
    }

    fn key_note(&self, words: &str, bad: bool) {
        self.s().set_key_note(words.into());
        self.s().set_key_bad(bad);
        self.sync_keys();
    }

    /// The keys as they are now, for the window that changes them.
    fn sync_keys(&self) {
        let st = self.set.borrow();
        let list: Vec<KeyLine> = KEY_ACTION_DEFS
            .iter()
            .map(|a| {
                let keys: Vec<SharedString> = effective_key_bindings(&st.key_bindings, a.id)
                    .iter()
                    .map(|k| display_key_label(k).into())
                    .collect();
                KeyLine {
                    id: a.id.into(),
                    label: a.label.into(),
                    keys: ModelRc::new(VecModel::from(keys)),
                    ..Default::default()
                }
            })
            .collect();
        self.s().set_keys(ModelRc::new(VecModel::from(list)));
    }

    /// `open` shows the window; for one action `wait` asks for a key, `none` takes its keys
    /// away and `first` brings back what it had at first (without an action: for all).
    pub fn change_key(self: &Rc<Self>, id: &str, what: &str) {
        let s = self.s();
        if what == "open" {
            self.key_note(
                "「変更」を押してキーを押すと、そのキーに割り当てます。",
                false,
            );
            return self.open_modal("keyset");
        }
        let Some(a) = KEY_ACTION_DEFS.iter().find(|a| a.id == id) else {
            s.set_key_wait("".into());
            self.change(|s| s.key_bindings.clear());
            return self.key_note("すべてのキーをデフォルトに戻しました", false);
        };
        let on = what == "wait" && s.get_key_wait() != id;
        if what == "wait" || s.get_key_wait() == id {
            s.set_key_wait(if on { id } else { "" }.into());
        }
        match what {
            "wait" => self.key_note(
                &if on {
                    format!("{}: キーを押してください（Escでキャンセル）", a.label)
                } else {
                    String::new()
                },
                false,
            ),
            "none" => {
                self.change(|s| drop(s.key_bindings.insert(id.into(), vec![])));
                self.key_note(&format!("{} の割り当てを解除しました", a.label), false);
            }
            _ => {
                self.change(|s| drop(s.key_bindings.remove(id)));
                self.key_note(&format!("{} をデフォルトに戻しました", a.label), false);
            }
        }
    }

    /// The key pressed while one was asked for.
    pub fn take_key(self: &Rc<Self>, text: &str, more: bool) {
        let s = self.s();
        let name = crate::key_name(text);
        if name.as_deref() == Some("Escape") {
            s.set_key_wait("".into());
            return self.key_note("キャンセルしました", false);
        }
        if more || name.as_deref() == Some("F") {
            return self.key_note("修飾キーとFキーは割り当てられません", true);
        }
        let Some(name) = name else { return };
        let id = s.get_key_wait();
        s.set_key_wait("".into());
        let taken = {
            let st = self.set.borrow();
            KEY_ACTION_DEFS.iter().find(|a| {
                a.id != id.as_str()
                    && effective_key_bindings(&st.key_bindings, a.id).contains(&name)
            })
        };
        let (key, label) = (
            display_key_label(&name),
            KEY_ACTION_DEFS
                .iter()
                .find(|a| a.id == id.as_str())
                .map_or("", |a| a.label),
        );
        match taken {
            Some(a) => self.key_note(&format!("「{key}」は「{}」で使われています", a.label), true),
            None => {
                self.change(|s| drop(s.key_bindings.insert(id.to_string(), vec![name])));
                self.key_note(&format!("{label} に {key} を割り当てました"), false);
            }
        }
    }

    /// A key pressed outside of any text field. Says whether it did something.
    pub fn shortcut(self: &Rc<Self>, name: &str) -> bool {
        if !self.s().get_choice_for().is_empty() {
            match name {
                "ArrowUp" => self.move_choice(-1),
                "ArrowDown" => self.move_choice(1),
                "Enter" | "Space" => self.pick_choice(self.s().get_choice_at().max(0) as usize),
                _ => return false,
            }
            return true;
        }
        if !self.s().get_modal().is_empty() {
            return false;
        }
        let action = {
            let st = self.set.borrow();
            KEY_ACTION_DEFS
                .iter()
                .find(|a| {
                    effective_key_bindings(&st.key_bindings, a.id)
                        .iter()
                        .any(|k| k == name)
                })
                .map(|a| a.id)
        };
        let s = self.s();
        if matches!(action, Some("volumeUp" | "volumeDown" | "mute")) {
            // How loud it is only shows beside the buttons.
            self.wake();
        }
        match action {
            Some("toggle") => self.toggle(),
            Some("seekBack") => self.seek_by(-5.),
            Some("seekForward") => self.seek_by(5.),
            Some("volumeUp") => self.set_volume((s.get_volume() + 0.05).min(1.)),
            Some("volumeDown") => self.set_volume((s.get_volume() - 0.05).max(0.)),
            Some("mute") => self.toggle_mute(),
            Some("next") => self.step_queue(true),
            Some("prev") => s.invoke_prev(),
            Some("queue") => self.open_panel("queue"),
            Some("lyrics") => self.open_panel("lyrics"),
            Some("expanded") => s.invoke_flip_player(),
            Some("share") => self.ask_share(),
            Some("theater") => s.invoke_toggle_theater(),
            Some("abLoop") => self.more("ab"),
            Some("search") => self.ui.invoke_focus_search(),
            Some("shortcuts") => self.show_keys(),
            _ => return false,
        }
        true
    }

    /// For tests: the settings page is only refreshed while it is open.
    pub fn refresh_if_open(&self) {
        if self.settings_open() {
            self.sync_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_its_own_name() {
        for (login, login_more) in [
            ("", false),
            ("", true),
            ("認証済み (x) [a]", true),
            ("ログイン完了後", true),
        ] {
            let around = Around {
                login: login.into(),
                login_more,
                ..Default::default()
            };
            let all = page(&AppSettings::default(), &around);
            let mut ids: Vec<String> = all
                .iter()
                .flat_map(|g| &g.lines)
                .flat_map(|l| &l.cells)
                .filter(|c| !c.id.is_empty())
                .map(|c| c.id.to_string())
                .collect();
            let n = ids.len();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), n);
            // Whatever can be pressed has a name to answer to.
            assert!(all
                .iter()
                .flat_map(|g| &g.lines)
                .flat_map(|l| &l.cells)
                .all(|c| c.kind != "chip" || !c.id.is_empty() || c.on));
        }
    }

    #[test]
    fn sliders_stand_where_the_current_app_has_them() {
        let all = page(&AppSettings::default(), &Around::default());
        let at = |id: &str| {
            all.iter()
                .flat_map(|g| &g.lines)
                .flat_map(|l| &l.cells)
                .find(|c| c.id == id)
                .unwrap()
                .at
        };
        for (id, place) in [
            ("eq-gain:0", 0.5),
            ("viz-strength", 0.5),
            ("blur", 0.5),
            ("viz-speed", 0.65),
        ] {
            assert!((at(id) - place).abs() < 1e-6, "{id} stands at {}", at(id));
        }
    }

    #[test]
    fn colours_are_read_as_written() {
        assert_eq!(hex("#c05f8e"), Some([192, 95, 142]));
        assert_eq!(hex_text([192, 95, 142]), "#c05f8e");
        assert_eq!(hex("#12"), None);
        assert_eq!(hex("月月"), None);
    }
}
