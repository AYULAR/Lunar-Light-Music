//! The desktop app: its screens drawn with Slint, on top of the other crates of this workspace.
// Without a console window next to it.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod art;
mod autostart;
mod backdrop;
mod card;
mod choose;
mod clip;
mod drive;
mod duo;
mod eq;
mod feed;
mod home_feed;
mod lists;
mod login;
mod lounge;
mod memory;
#[cfg(target_os = "linux")]
mod mpris;
mod outside;
mod pages;
mod panel;
mod pass;
mod phone;
#[cfg(feature = "probe")]
mod probe;
mod settings;
mod sift;
mod single;
#[cfg(windows)]
mod smtc;
mod splash;
mod stage;
mod stats;
mod tools;
mod tray;
mod update;
mod video;
mod viz;
mod webview;

/// The bundler writes into this text which kind of package it has made.
#[used]
static PACKAGE: [u8; 27] = *b"__TAURI_BUNDLE_TYPE_VAR_UNK";

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use art::{Art, Shape};
use image::RgbImage;
use llm_audio::AudioEngine;
use llm_core::{
    AppSettings, AudioSourceResolver, ListeningStats, PlaybackStatus, QueueState, RepeatMode,
    Track, VizColorMode,
};
use llm_storage::{
    AuthStore, DiskLruCache, HomeCacheStore, ImageDiskCache, LocalLists, PlaybackStateStore,
    SavedPlaybackState, SettingsStore, SqliteStore,
};
use llm_ytm::cookies::fetch_up_next_public;
use llm_ytm::guest::GuestContinuation;
use llm_ytm::sponsorblock::SponsorBlockClient;
use llm_ytm::{DirectResolver, YtDlpResolver, YtmClient};
use lunar_link::Command;
use serde_json::{json, Value};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

const FRAME: Duration = Duration::from_millis(16);
const EQ_STEP: Duration = Duration::from_millis(66);
const MAX_SKIPS: u32 = 3;
/// How often a song is tried again while there is no network.
const MAX_TRIES: u32 = 12;

/// The parts that work away from the window.
struct Back {
    rt: tokio::runtime::Handle,
    engine: Option<AudioEngine>,
    ytm: Option<YtmClient>,
    db: Option<SqliteStore>,
    /// The playlists that are only on this computer.
    own_lists: Option<LocalLists>,
    home: Option<HomeCacheStore>,
    /// The lyrics chosen by hand, one file for each song.
    picked_lyrics: Option<PathBuf>,
    update: std::sync::Mutex<update::Ready>,
    searches_file: Option<PathBuf>,
    settings: Option<SettingsStore>,
    auth: Option<AuthStore>,
    playback: Option<PlaybackStateStore>,
    cache: Option<Arc<DiskLruCache>>,
    resolver: Option<Arc<YtDlpResolver>>,
    /// Where the window to sign in keeps its cookies.
    login_profile: Option<PathBuf>,
    login: std::sync::Mutex<Option<login::Login>>,
    downloads: llm_ytm::download::DownloadManager,
    /// What others are told, and that there is something new.
    say: Arc<std::sync::RwLock<llm_api::ApiSnapshot>>,
    changed: tokio::sync::Notify,
    speed_bits: std::sync::atomic::AtomicU32,
    /// Whether the desktop really shows the icon in the tray.
    tray_there: std::sync::atomic::AtomicBool,
    /// Knows the pictures of the videos whose sound it was asked for.
    direct: Option<Arc<DirectResolver>>,
    art: Art,
}

/// Where the home page goes on.
#[derive(Clone)]
enum More {
    Guest(GuestContinuation),
    Own(String),
}

/// So long after the pointer has come to rest the buttons of the player leave.
const REST: Duration = Duration::from_millis(2800);

struct Anim {
    accent_from: [u8; 3],
    accent_to: [u8; 3],
    accent_now: [u8; 3],
    accent_at: Option<Instant>,
    fade_at: Option<Instant>,
    art_at: Option<Instant>,
    last: Instant,
    last_bands: Instant,
    eq_step: u32,
    hue: u32,
}

struct App {
    ui: Main,
    video: Rc<RefCell<Option<video::Video>>>,
    video_ready: Cell<bool>,
    /// What was asked of the picture: its lines and most frames a second.
    video_size: Cell<(u32, u32)>,
    /// The same video in another size, until it has a frame to go on with.
    next_video: RefCell<Option<video::Video>>,
    video_fit: Timer,
    /// The video of the song that plays, and those of songs before; `None` where there is none.
    clip: RefCell<Option<Track>>,
    clips: RefCell<HashMap<String, Option<Track>>>,
    /// The songs whose video is being looked for.
    looking: RefCell<HashSet<String>>,
    /// The last song that was switched by hand, and whether to its video.
    prefer_video: Cell<bool>,
    /// Nothing of the window can be seen.
    covered: Cell<bool>,
    rest: Timer,
    pressing: Cell<bool>,
    back: Arc<Back>,
    start: Instant,
    queue: RefCell<QueueState>,
    radio: Cell<u64>,
    pass: RefCell<pass::Pass>,
    passed_items: Rc<VecModel<Item>>,
    /// The song that songs like it were last asked for, and when.
    asked_on: RefCell<Option<(String, Instant)>>,
    items: RefCell<HashMap<String, Value>>,
    quick: Rc<VecModel<Item>>,
    sections: Rc<VecModel<Section>>,
    /// Search results or the open page, below what `pages` says about it.
    page: Rc<VecModel<Section>>,
    /// A song and its karaoke, and all of these, on the page that compares recordings.
    duo: Rc<VecModel<Duo>>,
    backs: Rc<VecModel<Item>>,
    page_items: RefCell<HashMap<String, Value>>,
    sift: RefCell<sift::Sift>,
    choice: RefCell<choose::Choice>,
    /// The rows of the open page in view: the first one and how many.
    page_seen: Cell<(usize, usize)>,
    pages: RefCell<pages::Pages>,
    menu: RefCell<(Value, i32, Vec<pages::Act>)>,
    suggests: Rc<VecModel<Suggest>>,
    suggest_items: RefCell<Vec<Value>>,
    suggest_turn: Cell<u64>,
    suggest_timer: Timer,
    searching: Cell<bool>,
    toast_turn: Cell<u64>,
    toast_timer: Timer,
    toast_action: RefCell<pages::ToastAction>,
    queue_list: RefCell<Option<String>>,
    /// Taken out of the queue at once, as long as that can be undone.
    cleared: RefCell<Vec<Track>>,
    queue_items: Rc<VecModel<Item>>,
    lyrics: RefCell<panel::Lyrics>,
    lyric_lines: Rc<VecModel<LyricLine>>,
    panel_timer: Timer,
    /// The rows of the queue in view: the first one and how many.
    queue_seen: Cell<(usize, usize)>,
    demo_position: f64,
    /// Counts what was asked for the home page.
    home_turn: Cell<u64>,
    /// What home shows, as far as it came with one answer.
    home_page: RefCell<Option<Value>>,
    more: RefCell<Option<More>>,
    loading_more: Cell<bool>,
    jacket: RefCell<Option<Arc<RgbImage>>>,
    /// The song whose picture is shown, and the number of the last drawing asked for:
    /// an earlier one, made for another size, may be ready later.
    art_for: RefCell<String>,
    art_turn: Cell<u32>,
    seeking: Cell<Option<bool>>,
    set: RefCell<AppSettings>,
    set_groups: Rc<VecModel<SetGroup>>,
    around: RefCell<settings::Around>,
    cookie_header: RefCell<String>,
    signing_in: Cell<bool>,
    save_timer: Timer,
    note_timer: Timer,
    viz_look: RefCell<viz::Look>,
    back_look: Cell<(bool, bool, u32, u32)>,
    /// The volume before it was muted.
    loud: Cell<f32>,
    like_edits: Cell<u64>,
    art_track: RefCell<Option<Track>>,
    ab: Cell<tools::Loop>,
    sleep: Cell<tools::Sleep>,
    sleep_timer: Timer,
    notice_timer: Timer,
    outside: RefCell<outside::Outside>,
    phone: RefCell<phone::Phone>,
    lounge: RefCell<lounge::Lounge>,
    lounge_picks: Rc<VecModel<bool>>,
    tell_timer: Timer,
    states_timer: Timer,
    splash: Timer,
    /// Put away in the tray.
    hidden: Cell<bool>,
    login_window: RefCell<Option<webview::Window>>,
    window_turn: Cell<u64>,
    lists: RefCell<lists::Lists>,
    /// Counts logins and logouts, and windows about playlists, so that late answers are dropped.
    login_turn: Cell<u64>,
    form_turn: Cell<u64>,
    side_lists: Rc<VecModel<Item>>,
    picks: Rc<VecModel<Item>>,
    picks_on: Rc<VecModel<bool>>,
    drop_timer: Timer,
    card: RefCell<Option<card::Card>>,
    stats: RefCell<ListeningStats>,
    stat_tracks: Rc<VecModel<StatRank>>,
    stat_artists: Rc<VecModel<StatRank>>,
    listen: RefCell<stats::Listen>,
    skipper: RefCell<SponsorBlockClient>,
    /// The next song was announced for this one.
    announced: RefCell<String>,
    skips: Cell<u32>,
    /// The end of the song was dealt with; what comes next is up to the listener.
    over: Cell<bool>,
    /// Another place was chosen after the end.
    moved: Cell<bool>,
    /// The next song was wanted at this time, when there was none yet.
    wanted: Cell<Option<Instant>>,
    /// Tries for this song without a network.
    tries: Cell<u32>,
    trouble_turn: Cell<u64>,
    network: Timer,
    /// The picture could not be had, and may be asked for again once the song plays.
    art_missing: Cell<bool>,
    art_again: Cell<bool>,
    error_seen: Cell<bool>,
    anim: RefCell<Anim>,
    viz: RefCell<viz::Viz>,
    stage: Rc<RefCell<stage::Scene>>,
    viz_on: Cell<bool>,
    fixed_viz: bool,
    frames: Timer,
    poll: Timer,
    resize: Timer,
    clock: Timer,
}

thread_local!(static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) });

/// Runs on the UI thread, from any thread.
fn on_ui(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let app = APP.with(|a| a.borrow().clone());
        if let Some(app) = app {
            f(&app);
        }
    });
}

pub fn fmt_secs(secs: f64) -> String {
    let s = secs.max(0.) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn track_to_js_item(t: &Track) -> Value {
    let artist = t.artists.join(", ");
    let sub: Vec<&str> = [artist.as_str(), t.album.as_deref().unwrap_or("")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    json!({
        "id": t.id, "title": t.title, "subtitle": sub.join(" • "), "kind": "song",
        "thumbnail": t.thumbnail_url.clone().unwrap_or_default(), "artistName": artist,
        "artistId": t.artist_id, "albumId": t.album_id, "albumName": t.album.clone().unwrap_or_default(),
        "duration": t.duration_secs.map(|s| fmt_secs(s as f64)).unwrap_or_default(), "durationSecs": t.duration_secs,
    })
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn js_item_to_track(v: &Value) -> Track {
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let artist = match text(v, "artistName") {
        "" => text(v, "subtitle").split(" • ").next().unwrap_or(""),
        a => a,
    };
    let secs = v["durationSecs"].as_u64().or_else(|| {
        let parts = text(v, "duration")
            .split(':')
            .map(|p| p.trim().parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()?;
        (parts.len() > 1).then(|| parts.iter().fold(0, |a, p| a * 60 + p))
    });
    Track {
        id: text(v, "id").into(),
        title: text(v, "title").into(),
        artists: some(artist).into_iter().collect(),
        artist_id: some(text(v, "artistId")),
        album: some(text(v, "albumName")),
        album_id: some(text(v, "albumId")),
        duration_secs: secs,
        thumbnail_url: some(text(v, "thumbnail")),
    }
}

fn is_song(v: &Value) -> bool {
    matches!(text(v, "kind"), "song" | "video")
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        2. * t * t
    } else {
        1. - (-2. * t + 2.).powi(2) / 2.
    }
}

fn greeting() -> &'static str {
    match chrono::Timelike::hour(&chrono::Local::now()) {
        4..=10 => "おはようございます",
        11..=16 => "こんにちは",
        _ => "こんばんは",
    }
}

impl App {
    fn s(&self) -> S<'_> {
        self.ui.global::<S>()
    }

    fn scale(&self) -> f32 {
        self.ui.window().scale_factor()
    }

    fn win(&self) -> (f32, f32) {
        let s = self.ui.window().size().to_logical(self.scale());
        (s.width.max(100.), s.height.max(100.))
    }

    // ---- home ----

    fn item(&self, v: &Value) -> Item {
        self.items
            .borrow_mut()
            .insert(text(v, "id").into(), v.clone());
        Self::make_item(v)
    }

    fn add_sections(&self, sections: &[Value]) {
        for s in sections {
            let items = s["items"].as_array().map_or(&[][..], |v| v);
            if items.is_empty() {
                continue;
            }
            let (rows, cards): (Vec<&Value>, Vec<&Value>) = items.iter().partition(|v| is_song(v));
            let model = |l: Vec<&Value>| {
                ModelRc::new(VecModel::from(
                    l.into_iter().map(|v| self.item(v)).collect::<Vec<_>>(),
                ))
            };
            self.sections.push(Section {
                title: text(s, "title").into(),
                cards: model(cards),
                rows: model(rows),
                carousel: false,
                numbered: false,
                thumbs: true,
            });
        }
    }

    /// Home as it was last time, until the fresh one is there.
    fn show_last_home(self: &Rc<Self>) {
        let Some(last) = self
            .back
            .home
            .as_ref()
            .and_then(|h| h.load_with_max_age(HOME_KEPT_MS))
        else {
            return;
        };
        if last.authenticated == self.back.client().is_some() {
            self.show_home(&last.page);
            *self.home_page.borrow_mut() = Some(last.page);
        }
    }

    fn fresh_home(self: &Rc<Self>, page: Value) {
        if let Some(store) = self.back.home.clone() {
            let (page, own) = (page.clone(), self.back.client().is_some());
            self.back.rt.spawn_blocking(move || store.save(&page, own));
        }
        let shown = self.home_page.borrow().clone();
        if shown.as_ref() == Some(&page) || shown.is_some() && self.s().get_scroll_y() > 8. {
            // Nothing new, or it would change under the hands of who reads it.
            return;
        }
        if shown.is_some() {
            self.s().set_intro(false);
        }
        self.s().set_home_error("".into());
        self.show_home(&page);
        *self.home_page.borrow_mut() = Some(page);
    }

    fn show_home(self: &Rc<Self>, page: &Value) {
        // Pictures that are there already stay for the entries that do.
        let ready = |m: ModelRc<Item>| {
            m.iter()
                .filter(|i| i.ready)
                .map(|i| (i.id.clone(), i))
                .collect::<HashMap<_, _>>()
        };
        let quick_art = ready(ModelRc::from(
            self.quick.clone() as Rc<dyn Model<Data = Item>>
        ));
        let (mut card_art, mut row_art) = (HashMap::new(), HashMap::new());
        for s in self.sections.iter() {
            card_art.extend(ready(s.cards));
            row_art.extend(ready(s.rows));
        }
        let keep = |mut item: Item, art: &HashMap<SharedString, Item>| {
            if let Some(old) = art.get(&item.id).filter(|o| o.kind == item.kind) {
                (item.img, item.ready, item.asked) = (old.img.clone(), true, true);
            }
            item
        };
        self.items.borrow_mut().clear();
        self.sections.set_vec(vec![]);
        let quick = page["quickPicks"].as_array().cloned().unwrap_or_default();
        self.quick.set_vec(
            quick
                .iter()
                .map(|v| keep(self.item(v), &quick_art))
                .collect::<Vec<_>>(),
        );
        self.add_sections(page["sections"].as_array().map_or(&[], |v| v));
        for s in self.sections.iter() {
            for (model, art) in [(&s.cards, &card_art), (&s.rows, &row_art)] {
                for i in 0..if art.is_empty() { 0 } else { model.row_count() } {
                    if let Some(item) = model.row_data(i).filter(|it| art.contains_key(&it.id)) {
                        model.set_row_data(i, keep(item, art));
                    }
                }
            }
        }
        self.s().set_loading_home(false);
        self.s().set_home_error("".into());
        self.want(ModelKey::Quick, 0, usize::MAX);
        self.sweep_lists();
        // Only what is on screen when the page appears slides in.
        let me = self.clone();
        Timer::single_shot(Duration::from_millis(1100), move || me.s().set_intro(false));
    }

    /// Fetches the pictures of the entries from `first` on that are about to be seen.
    fn want(&self, key: ModelKey, first: usize, count: usize) {
        let Some(model) = key.find(self) else { return };
        let (w, _) = self.win();
        let wide = w - if w <= 900. { 66. } else { 228. } - 76.;
        let cols = ((wide + 18.) / 176.).floor().max(1.);
        let mut side = (wide - (cols - 1.) * 18.) / cols;
        if key.section(self).is_some_and(|s| s.carousel) {
            side = 172.;
        }
        let cards = matches!(key, ModelKey::Cards(..));
        let n = model.row_count();
        for i in first..first.saturating_add(count).min(n) {
            let Some(mut item) = model.row_data(i) else {
                continue;
            };
            if item.ready || item.asked || !item.thumb {
                continue;
            }
            item.asked = true;
            let id = item.id.clone();
            let url = if key == ModelKey::Queue {
                self.queue_thumb(i)
            } else if key == ModelKey::Passed {
                self.passed_thumb(i)
            } else {
                self.known(&item)
                    .map(|v| text(&v, "thumbnail").to_string())
                    .unwrap_or_default()
            };
            let shape = match (key, item.kind.as_str()) {
                (ModelKey::Cards(..), kind) => Shape::Square {
                    side: side.round() - 2.,
                    round: kind == "artist",
                },
                (ModelKey::Quick, _) => Shape::Strip { radius: 9. },
                (ModelKey::Queue | ModelKey::Passed, _) => Shape::Strip { radius: 12. },
                (_, "artist") => Shape::Tile {
                    side: 48.,
                    radius: 24.,
                },
                (_, "video") => Shape::Video,
                _ => Shape::Strip { radius: 10. },
            };
            model.set_row_data(i, item);
            let url = if cards {
                art::resized(&url, ((side * self.scale()) as u32).max(120))
            } else {
                url
            };
            self.load(&url, shape, key, i, &id);
        }
        // Of a long list only the pictures around the window are kept.
        if n > 300 && !cards {
            let near = first.saturating_sub(100)..first.saturating_add(count).saturating_add(100);
            for i in (0..n).filter(|i| !near.contains(i)) {
                if let Some(mut item) = model.row_data(i).filter(|it| it.ready) {
                    (item.ready, item.asked, item.img) = (false, false, Image::default());
                    model.set_row_data(i, item);
                }
            }
        }
    }

    fn load(&self, url: &str, shape: Shape, key: ModelKey, i: usize, id: &str) {
        if url.is_empty() {
            return;
        }
        let (art, scale) = (self.back.art.patient(), self.scale());
        let (url, id) = (url.to_string(), id.to_string());
        self.back.rt.spawn(async move {
            let Some(px) = art.thumb(url, shape, scale).await else {
                return;
            };
            on_ui(move |app| {
                let img = Image::from_rgba8(px);
                if matches!(key, ModelKey::TopTracks | ModelKey::TopArtists) {
                    app.put_rank_art(key == ModelKey::TopArtists, i, &id, img);
                    return;
                }
                if key == ModelKey::Suggest {
                    if let Some(mut s) = app
                        .suggests
                        .row_data(i)
                        .filter(|s| s.item.id == id.as_str())
                    {
                        (s.item.img, s.item.ready) = (img, true);
                        app.suggests.set_row_data(i, s);
                    }
                    return;
                }
                let Some(model) = key.find(app) else { return };
                if let Some(mut it) = model.row_data(i).filter(|it| it.id == id.as_str()) {
                    (it.img, it.ready) = (img, true);
                    model.set_row_data(i, it);
                }
            });
        });
    }

    fn fetch_home(self: &Rc<Self>) {
        self.s().set_loading_home(self.home_page.borrow().is_none());
        self.s().set_home_error("".into());
        self.ask_home(0);
    }

    /// Asks again later, without a word, when the connection did not bring the home page.
    fn home_later(self: &Rc<Self>, tries: usize) {
        let wait = [5, 10, 20, 40, 60].get(tries).copied().unwrap_or(120);
        let (me, turn) = (self.clone(), self.home_turn.get());
        Timer::single_shot(Duration::from_secs(wait), move || {
            if me.home_turn.get() == turn {
                me.ask_home(tries + 1);
            }
        });
    }

    fn ask_home(self: &Rc<Self>, tries: usize) {
        let shown = self.home_page.borrow().is_some();
        let turn = self.home_turn.get() + 1;
        self.home_turn.set(turn);
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            if let Some(client) = back.client() {
                let own = client.fetch_home_feed(None).await;
                if own.is_err() && shown {
                    // The page for everyone does not take the place of one's own.
                    return on_ui(move |app| {
                        if app.home_turn.get() == turn {
                            app.home_later(tries);
                        }
                    });
                }
                if let Ok((sections, next)) = own {
                    if !sections.is_empty() {
                        let (quick, sections) = home_feed::split_quick_picks(
                            home_feed::with_straplines(sections, &back.account()),
                        );
                        return on_ui(move |app| {
                            if app.home_turn.get() == turn {
                                *app.more.borrow_mut() = next.map(More::Own);
                                app.fresh_home(
                                    json!({ "quickPicks": quick, "sections": sections }),
                                );
                            }
                        });
                    }
                }
            }
            let Some(ytm) = &back.ytm else { return };
            let played = back
                .db
                .as_ref()
                .and_then(|d| d.recent_tracks(60).ok())
                .unwrap_or_default();
            let seeds = home_feed::pick_seeds(&played);
            let related = |i: usize| {
                let seed = seeds.get(i).cloned();
                async move {
                    let seed = seed?;
                    let shelves = ytm.fetch_related_shelves(&seed.id).await.ok()?;
                    Some(home_feed::RelatedShelves { seed, shelves })
                }
            };
            let (home, explore, a, b, c) = tokio::join!(
                ytm.fetch_guest_home(None),
                ytm.fetch_guest_explore(),
                related(0),
                related(1),
                related(2)
            );
            let error = home.as_ref().err().cloned();
            let (home, next) = home.unwrap_or_default();
            let explore = explore.unwrap_or_default();
            let related: Vec<_> = [a, b, c].into_iter().flatten().collect();
            let empty = home.is_empty() && explore.is_empty() && related.is_empty();
            let page = home_feed::build_guest_page(&played, related, home, explore, next.is_some());
            on_ui(move |app| {
                // Someone signed in or out meanwhile.
                if app.home_turn.get() != turn {
                    return;
                }
                if empty {
                    app.home_later(tries);
                    if app.home_page.borrow().is_some() {
                        return;
                    }
                    app.s().set_loading_home(false);
                    app.s().set_home_error(
                        error
                            .unwrap_or_else(|| {
                                "ネットワーク接続を確認して再試行してください。".into()
                            })
                            .into(),
                    );
                    return;
                }
                *app.more.borrow_mut() = next.map(More::Guest);
                app.fresh_home(page);
            });
        });
    }

    fn fetch_more(&self) {
        if self.loading_more.get() {
            return;
        }
        let Some(next) = self.more.borrow_mut().take() else {
            return;
        };
        self.loading_more.set(true);
        let turn = self.home_turn.get();
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let again = next.clone();
            let got = match (next, &back.ytm, back.client()) {
                (More::Guest(next), Some(ytm), _) => ytm
                    .fetch_guest_home(Some(&next))
                    .await
                    .map(|(s, n)| (s, n.map(More::Guest))),
                (More::Own(next), _, Some(client)) => client
                    .fetch_home_feed(Some(&next))
                    .await
                    .map(|(s, n)| (s, n.map(More::Own))),
                _ => Err(String::new()),
            };
            if got.is_err() {
                // Scrolling on tries again, but not all the time.
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            on_ui(move |app| {
                app.loading_more.set(false);
                if app.home_turn.get() != turn {
                    return;
                }
                match got {
                    Ok((sections, next)) => {
                        *app.more.borrow_mut() = next;
                        app.add_sections(&home_feed::with_straplines(
                            sections,
                            &app.back.account(),
                        ));
                        app.sweep_lists();
                    }
                    Err(_) => *app.more.borrow_mut() = Some(again),
                }
            });
        });
    }

    // ---- playback ----

    fn open(self: &Rc<Self>, item: Item) {
        if let Some(v) = self.known(&item) {
            self.open_value(&v);
        }
    }

    /// Plays a song picked by hand and fills the queue with what goes on from it.
    /// `list` is the album, playlist or radio it is part of, `index` its place in the queue.
    fn start(self: &Rc<Self>, track: Track, list: Option<String>, index: Option<usize>) {
        // A song of the queue is jumped to; another one joins those that are there.
        let at = (list.is_none() || list == *self.queue_list.borrow())
            .then(|| self.queue.borrow().find(&track.id, index))
            .flatten();
        match at.filter(|_| self.in_lounge()) {
            Some(i) => return self.play_at(i),
            None if self.lounge_starts(vec![track.clone()]) => return,
            None => {}
        }
        self.fresh_start();
        let id = track.id.clone();
        let mut fresh = false;
        let known = {
            let mut q = self.queue.borrow_mut();
            let same = list.is_none() || list == *self.queue_list.borrow();
            let at = (same && q.items.len() > 1)
                .then(|| q.find(&id, index))
                .flatten();
            match at {
                Some(i) => q.current_index = Some(i),
                None => {
                    q.items = vec![track.clone()];
                    q.current_index = Some(0);
                    q.restart_shuffle();
                    *self.queue_list.borrow_mut() = list.clone();
                    fresh = true;
                }
            }
            at.is_some()
        };
        if fresh {
            self.pass_anew();
        }
        self.play(track);
        if known || self.back.ytm.is_none() {
            return;
        }
        let turn = self.radio.get() + 1;
        self.radio.set(turn);
        let client = self.back.client();
        self.back.rt.spawn(async move {
            let Ok(tracks) = up_next(client, &id, list.as_deref()).await else {
                return;
            };
            on_ui(move |app| {
                let mut q = app.queue.borrow_mut();
                if app.radio.get() != turn
                    || tracks.is_empty()
                    || q.current().map(|t| &t.id) != Some(&id)
                {
                    return;
                }
                let first = q.items[0].clone();
                q.items = tracks;
                q.current_index = q.items.iter().position(|t| t.id == id);
                if q.current_index.is_none() {
                    q.items.insert(0, first);
                    q.current_index = Some(0);
                }
                if pass::automatic(list.as_deref()) {
                    app.came_alone(q.items.iter().map(|t| &t.id).filter(|t| **t != id));
                }
                let next = q.peek_next().cloned();
                // The answer also knows the artist and album of the song itself.
                drop(q);
                app.sync_queue();
                if app.s().get_panel() == "queue" {
                    app.ui.invoke_queue_to_now();
                }
                app.ready(next);
            });
        });
    }

    /// Close behind the last song of the queue, songs like it are lined up.
    fn go_on(self: &Rc<Self>, cur: &Track) {
        const AGAIN: Duration = Duration::from_secs(30);
        if self.is_guest() {
            return;
        }
        let last = {
            let mut q = self.queue.borrow_mut();
            q.repeat == RepeatMode::Off && q.peek_next().is_none()
        };
        if !last || self.back.ytm.is_none() || !self.set.borrow().auto_continue {
            return;
        }
        {
            // Without an answer it asks again, but not at every look.
            let mut asked = self.asked_on.borrow_mut();
            if asked
                .as_ref()
                .is_some_and(|(id, at)| *id == cur.id && at.elapsed() < AGAIN)
            {
                return;
            }
            *asked = Some((cur.id.clone(), Instant::now()));
        }
        let (client, id, turn) = (self.back.client(), cur.id.clone(), self.radio.get());
        self.back.rt.spawn(async move {
            let radio = format!("RDAMVM{id}");
            let Ok(tracks) = up_next(client, &id, Some(&radio)).await else {
                return;
            };
            on_ui(move |app| {
                let tracks = app.worth_playing(tracks);
                let next = {
                    let mut q = app.queue.borrow_mut();
                    let before = q.items.len();
                    if app.radio.get() != turn
                        || q.repeat != RepeatMode::Off
                        || q.current().map(|t| &t.id) != Some(&id)
                        || q.peek_next().is_some()
                        || !line_up(&mut q.items, tracks)
                    {
                        return;
                    }
                    app.came_alone(q.items[before..].iter().map(|t| &t.id));
                    q.peek_next().cloned()
                };
                app.sync_queue();
                app.ready(next);
                // The song was over, or the next one asked for, before the answer came.
                if app
                    .wanted
                    .take()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
                {
                    app.step_queue(true);
                }
            });
        });
    }

    /// Plays one of these songs, with all of them as the queue.
    fn start_all(self: &Rc<Self>, songs: &[Value], at: usize, list: Option<String>) {
        if self.in_lounge()
            && self.lounge_starts(songs[at..].iter().map(js_item_to_track).collect())
        {
            return;
        }
        self.fresh_start();
        // An answer still on its way is for another queue.
        self.radio.set(self.radio.get() + 1);
        let items: Vec<Track> = songs.iter().map(js_item_to_track).collect();
        let track = items[at].clone();
        {
            let mut q = self.queue.borrow_mut();
            q.items = items;
            q.current_index = Some(at);
            q.restart_shuffle();
        }
        self.pass_anew();
        // Albums and the like may not say which list they are; someone chose them.
        if list.is_some() && pass::automatic(list.as_deref()) {
            let q = self.queue.borrow();
            self.came_alone(q.items.iter().map(|t| &t.id).filter(|t| **t != track.id));
        }
        *self.queue_list.borrow_mut() = list;
        self.play(track);
    }

    fn play(self: &Rc<Self>, track: Track) {
        self.play_with(track, None);
    }

    /// `fade` blends the song before into this one over so many seconds.
    fn play_with(self: &Rc<Self>, track: Track, fade: Option<u32>) {
        let s = self.s();
        self.finish_listening();
        s.set_next_open(false);
        self.announced.borrow_mut().clear();
        if !s.get_id().is_empty() && s.get_id() != track.id.as_str() {
            self.notify_song(&track);
        }
        if self.set.borrow().toast_enabled
            && !s.get_id().is_empty()
            && s.get_id() != track.id.as_str()
        {
            self.toast_with(
                &track.title,
                &track.artists.join(", "),
                track.thumbnail_url.as_deref().unwrap_or(""),
                pages::ToastAction::Player,
                4500,
            );
        }
        s.set_id(track.id.as_str().into());
        s.set_title(track.title.as_str().into());
        s.set_artist(track.artists.join(", ").into());
        s.set_album(track.album.clone().unwrap_or_default().into());
        s.set_position(0.);
        s.set_cur_time("0:00".into());
        s.set_dur_time(fmt_secs(track.duration_secs.unwrap_or(0) as f64).into());
        s.set_status("読み込み中".into());
        self.notice("", false);
        self.clear_ab("");
        self.load_like(&track.id);
        s.set_playing(true);
        self.error_seen.set(false);
        self.begins();
        self.art_again.set(true);
        let source = self.clip_begins(&track);
        self.show_art(&track);
        self.sync_queue();
        self.lyrics_for_new_song();
        let next = self.queue.borrow_mut().peek_next().cloned();
        if let Some(e) = &self.back.engine {
            e.play_from(track, source, fade.unwrap_or(0));
        }
        self.ready(next);
        self.look_for_clip();
        self.picture_due();
        self.watch(100);
        self.animate();
    }

    /// Something is about to play: what was to happen after the end or an error no longer is.
    pub fn begins(&self) {
        self.over.set(false);
        self.moved.set(false);
        self.wanted.set(None);
        self.network.stop();
    }

    /// Someone chose a song: what went wrong before no longer counts.
    pub fn fresh_start(&self) {
        self.skips.set(0);
        self.tries.set(0);
    }

    /// Starts the song once more, from this place on.
    pub fn play_again(self: &Rc<Self>, at: f64) {
        let Some(e) = &self.back.engine else { return };
        let Some(track) = e.snapshot().current_track else {
            return;
        };
        self.play(track);
        if at > 0. {
            e.seek(at);
        }
    }

    /// To a place someone chose. A song that was over goes on from there.
    pub fn go_to(self: &Rc<Self>, to: f64) {
        if self.asks_host(Command::Seek { position: to * 1e3 }) {
            return;
        }
        if let Some(e) = &self.back.engine {
            self.moved.set(true);
            e.seek(to);
        }
    }

    fn step_queue(self: &Rc<Self>, forward: bool) {
        if self.asks_host(if forward {
            Command::Next
        } else {
            Command::Previous
        }) {
            return;
        }
        let t = {
            let mut q = self.queue.borrow_mut();
            if forward {
                q.advance_next().cloned()
            } else {
                q.go_prev().cloned()
            }
        };
        if let Some(t) = t {
            self.play(t);
        } else if forward {
            // Songs like the last one may still be on their way.
            self.wanted.set(Some(Instant::now()));
            let cur = self.queue.borrow().current().cloned();
            if let Some(cur) = cur {
                self.go_on(&cur);
            }
        }
    }

    /// The lines and frames that were chosen, or as many lines as the place for the picture has.
    fn video_want(&self) -> (u32, u32) {
        let st = self.set.borrow();
        let light = st.lightweight_mode;
        let fps = st.video_fps.clamp(1, if light { 30 } else { 60 });
        if st.video_lines > 0 {
            let lines = if light {
                st.video_lines.min(480)
            } else {
                st.video_lines
            };
            return (lines, fps);
        }
        drop(st);
        let (w, h) = self.win();
        let wide = if self.s().get_theater() {
            w.min(h * 16. / 9.)
        } else {
            let inner = w - if w <= 900. { 66. } else { 228. } - 72.;
            (inner * 0.42).clamp(280., 640.) - 22.
        };
        let lines = wide * self.scale() * 9. / 16.;
        // A little more is not worth the next size.
        let fits = [360, 480, 720]
            .into_iter()
            .find(|n| *n as f32 * 1.15 >= lines)
            .unwrap_or(1080);
        let fits = if light { fits.min(480) } else { fits };
        // A small picture does not show more frames.
        (fits, if fits > 480 { fps } else { fps.min(30) })
    }

    /// The shadow of the cover's frame, for the shape of the picture.
    fn video_shadow(&self) {
        if self.s().get_theater() {
            return;
        }
        let (w, _) = self.win();
        let inner = w - if w <= 900. { 66. } else { 228. } - 72.;
        let side = (inner * 0.42).clamp(280., 640.);
        let (_light, flat, ..) = self.back_look.get();
        if flat {
            self.s().set_art_shadow(Image::default());
            return;
        }
        let tall = side / self.s().get_video_aspect().max(0.1);
        let shadow = backdrop::frame_shadow(side, tall, None);
        self.s().set_art_shadow(Image::from_rgba8(shadow));
    }

    fn start_video(self: &Rc<Self>) {
        let want = self.video_want();
        self.video_size.set(want);
        // The last frame of the one before stays until the first of this one.
        self.stop_video();
        let v = video::Video::start(&self.back, &self.heard().0, want);
        *self.video.borrow_mut() = Some(v);
    }

    fn stop_video(&self) {
        self.video.borrow_mut().take();
        self.next_video.borrow_mut().take();
    }

    /// The place for the picture has another size. The one that runs goes on until the fitting
    /// one has a frame, and a size that is only passed through is left out.
    pub fn fit_video(self: &Rc<Self>) {
        if self.video.borrow().is_none() || self.video_size.get() == self.video_want() {
            return;
        }
        // Fewer lines only save work, which can wait for whoever comes right back.
        let ms = match self.video_want().0 > self.video_size.get().0 {
            true => 250,
            false => 2500,
        };
        let me = self.clone();
        let wait = Duration::from_millis(ms);
        self.video_fit.start(TimerMode::SingleShot, wait, move || {
            let want = me.video_want();
            if me.video.borrow().is_none() || me.video_size.replace(want) == want {
                return;
            }
            // Before the first frame there is nothing to go on with.
            if !me.s().get_has_video() {
                me.start_video();
                return;
            }
            me.next_video.borrow_mut().take();
            let v = video::Video::start(&me.back, &me.heard().0, want);
            *me.next_video.borrow_mut() = Some(v);
        });
    }

    /// Lets the window take pictures drawn on the graphics card, from the first time there is one.
    pub fn connect_card(&self) {
        if !self.video_ready.replace(true) {
            if let Err(e) = video::attach(&self.ui, &self.video, &self.stage) {
                eprintln!("card: {e}");
                self.stage.borrow_mut().broken = true;
                self.set_accent(self.anim.borrow().accent_now);
            }
        }
    }

    /// With a picture the bars move with its frames, so that the window is drawn once for both.
    fn picture_came(self: &Rc<Self>) {
        let ready = self.next_video.borrow().as_ref().is_some_and(|v| v.due());
        if ready {
            let next = self.next_video.borrow_mut().take();
            *self.video.borrow_mut() = next;
        }
        if !self.frames.running() {
            self.anim.borrow_mut().last = Instant::now() - Duration::from_millis(40);
            self.frame();
        }
        self.ui.window().request_redraw();
    }

    /// The buttons of the player are there while the pointer moves, and a little longer.
    pub fn wake(self: &Rc<Self>) {
        if !self.s().get_expanded() {
            return;
        }
        self.s().set_awake(true);
        let me = self.clone();
        self.rest.start(TimerMode::SingleShot, REST, move || {
            match me.pressing.get() {
                true => me.wake(),
                false => me.sleep_tools(),
            }
        });
    }

    pub fn sleep_tools(&self) {
        self.rest.stop();
        self.s().set_awake(false);
    }

    fn toggle(self: &Rc<Self>) {
        if self.s().get_id().is_empty() {
            return;
        }
        if self.asks_host(if self.host_plays() {
            Command::Pause
        } else {
            Command::Play
        }) {
            return;
        }
        // What goes on at the phone comes back here.
        if self.at_phone() {
            return self.where_to(false);
        }
        let Some(e) = &self.back.engine else { return };
        let snap = e.snapshot();
        self.wanted.set(None);
        match snap.status {
            PlaybackStatus::Ended if self.moved.get() => self.play_again(snap.position_secs),
            PlaybackStatus::Ended => {
                let more = self.queue.borrow_mut().peek_next().is_some();
                if more {
                    self.step_queue(true);
                } else {
                    self.play_again(0.);
                }
            }
            // It waits for the network, and the button shows that it can be stopped.
            PlaybackStatus::Error(_) if self.tries.get() > 0 => self.hold(),
            PlaybackStatus::Error(_) => {
                self.fresh_start();
                self.play_again(snap.position_secs);
            }
            _ => {
                self.tries.set(0);
                e.play_or_pause();
                self.watch(30);
            }
        }
    }

    /// Pauses, and ends the waiting for whatever would start a song again.
    pub fn hold(self: &Rc<Self>) {
        self.wanted.set(None);
        self.tries.set(0);
        self.network.stop();
        if let Some(e) = &self.back.engine {
            e.set_paused(true);
        }
        self.watch(30);
    }

    /// The song could not be played. Another one is no better off without a network:
    /// that is waited for, and only a song that is refused is passed over.
    fn trouble(self: &Rc<Self>) {
        self.error_seen.set(true);
        let turn = self.trouble_turn.get() + 1;
        self.trouble_turn.set(turn);
        let ytm = self.back.ytm.clone();
        self.back.rt.spawn(async move {
            let online = match ytm {
                Some(ytm) => ytm.online().await,
                None => true,
            };
            on_ui(move |app| {
                let Some(e) = &app.back.engine else { return };
                let snap = e.snapshot();
                if app.trouble_turn.get() != turn
                    || !matches!(snap.status, PlaybackStatus::Error(_))
                    || e.is_paused_intent()
                {
                    return;
                }
                let stored = || {
                    let next = app.queue.borrow_mut().peek_next().cloned();
                    let cache = app.back.cache.as_ref();
                    next.zip(cache).is_some_and(|(n, c)| {
                        snap.current_track.as_ref().is_some_and(|t| t.id != n.id)
                            && c.contains(&app.source_of(&n).id)
                    })
                };
                if online && app.tries.take() > 0 {
                    // It has just come back.
                    app.play_again(snap.position_secs);
                } else if online || stored() {
                    app.tries.set(0);
                    app.pass_over();
                } else {
                    app.wait_for_network(snap.position_secs);
                }
            });
        });
    }

    fn pass_over(self: &Rc<Self>) {
        if !self.is_guest()
            && self.skips.get() < MAX_SKIPS
            && self.sleep.get() != tools::Sleep::SongEnd
            && self.queue.borrow().items.len() > 1
        {
            self.skips.set(self.skips.get() + 1);
            let me = self.clone();
            self.poll.start(
                TimerMode::SingleShot,
                Duration::from_millis(1500),
                move || me.step_queue(true),
            );
        }
    }

    fn wait_for_network(self: &Rc<Self>, at: f64) {
        let tries = self.tries.get() + 1;
        if tries > MAX_TRIES {
            return self.hold();
        }
        self.tries.set(tries);
        let me = self.clone();
        self.network.start(
            TimerMode::SingleShot,
            Duration::from_secs(u64::from(tries * 2).min(20)),
            move || me.play_again(at),
        );
        self.watch(1);
    }

    /// Looks at the player again after `ms`, then as often as its state needs.
    /// Nothing is looked at while nothing plays.
    fn watch(self: &Rc<Self>, ms: u64) {
        let me = self.clone();
        self.poll.start(
            TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || me.look(),
        );
    }

    fn look(self: &Rc<Self>) {
        let Some(e) = &self.back.engine else { return };
        let snap = e.snapshot();
        let s = self.s();
        if s.get_id().is_empty() {
            return;
        }
        let paused = e.is_paused_intent();
        // Tried again and again until there is a network.
        let trying = self.tries.get() > 0
            && !paused
            && matches!(
                snap.status,
                PlaybackStatus::Loading | PlaybackStatus::Error(_)
            );
        let loading = trying
            || snap.waiting_for_network
            || (snap.status == PlaybackStatus::Loading && !paused);
        let playing = snap.status == PlaybackStatus::Playing && !snap.waiting_for_network;
        let next_line = self.mark_line(snap.position_secs);
        let status = match &snap.status {
            _ if trying => "ネットワークの復帰を待っています".into(),
            PlaybackStatus::Error(e) => format!("再生できませんでした: {e}"),
            _ if playing => "再生中".into(),
            _ if snap.waiting_for_network => "ネットワークの復帰を待っています".into(),
            _ if loading => "読み込み中".into(),
            _ if self.at_phone() => "スマホで再生中".into(),
            _ => "一時停止中".into(),
        };
        s.set_status(status.into());
        if s.get_playing() != (playing || loading) {
            s.set_playing(playing || loading);
        }
        if self.seeking.get().is_none() && snap.duration_secs > 0. {
            s.set_position((snap.position_secs / snap.duration_secs).clamp(0., 1.) as f32);
            s.set_cur_time(fmt_secs(snap.position_secs).into());
            s.set_dur_time(fmt_secs(snap.duration_secs).into());
        }
        if playing {
            self.fresh_start();
            if self.art_missing.get() && self.art_again.take() {
                let track = self.art_track.borrow().clone();
                if let Some(t) = track {
                    self.show_art(&t);
                }
            }
            self.lyrics_ahead(snap.position_secs);
            self.count_listening(snap.current_track.as_ref());
            if let Some(cur) = snap
                .current_track
                .as_ref()
                .filter(|_| snap.position_secs > 4.)
            {
                self.go_on(cur);
            }
            if self.near_the_end(e, &snap) {
                return;
            }
        } else if paused {
            self.listen.borrow_mut().paused(Instant::now());
        }
        self.look_for_phone(&snap);
        self.picture_due();
        self.tell(&snap);
        self.animate();
        match snap.status {
            // Whoever looks again after the end does not start anything.
            PlaybackStatus::Ended if self.over.replace(true) => {}
            PlaybackStatus::Ended => {
                self.moved.set(false);
                // Moved to its end while paused, the song waits there.
                if self.is_guest() {
                    // The next song comes from the one who invited.
                    if self.slept() {
                        self.end_lounge();
                    }
                } else if !self.slept() && !paused {
                    self.step_queue(true);
                }
            }
            PlaybackStatus::Error(_) if paused => self.error_seen.set(true),
            // The next try is on its way.
            PlaybackStatus::Error(_) if self.network.running() => {}
            PlaybackStatus::Error(_) => self.trouble(),
            _ if loading => self.watch(100),
            _ if playing => {
                // Close to the end it looks more often, so that the next song follows at once.
                let left = ((snap.duration_secs - snap.position_secs)
                    .min(self.ab_left(snap.position_secs).unwrap_or(f64::MAX))
                    .max(0.)
                    * 1000.) as u64;
                let line = next_line.map_or(250, |s| (s * 1000.).ceil() as u64 + 5);
                self.watch(if snap.duration_secs > 0. {
                    left.min(line).clamp(16, 250)
                } else {
                    250
                });
            }
            _ => {}
        }
    }

    /// What the settings do while a song plays. Says whether the next one has begun.
    fn near_the_end(self: &Rc<Self>, e: &AudioEngine, snap: &llm_core::PlaybackSnapshot) -> bool {
        let Some(cur) = &snap.current_track else {
            return false;
        };
        if self.is_guest() {
            return false;
        }
        let st = self.set.borrow();
        let left = snap.duration_secs - snap.position_secs;
        if st.sponsor_block_enabled {
            let skip = self.skipper.borrow_mut().check_skip(
                &self.back.rt,
                &self.heard().0,
                snap.position_secs,
                snap.duration_secs,
                &st.sponsor_block_categories,
            );
            if let Some((_, to)) = skip {
                e.seek(to);
            }
        }
        let (next, shuffled) = {
            let mut q = self.queue.borrow_mut();
            (q.peek_next().cloned().filter(|t| t.id != cur.id), q.shuffle)
        };
        if left > 5. || left <= 0. {
            if !self.announced.borrow().is_empty() {
                self.announced.borrow_mut().clear();
                self.s().set_next_open(false);
            }
        } else if let Some(n) = next
            .as_ref()
            .filter(|_| st.notify_next_up && !shuffled && *self.announced.borrow() != cur.id)
        {
            *self.announced.borrow_mut() = cur.id.clone();
            self.announce(n);
        }
        if next.is_some()
            && llm_audio::should_trigger_crossfade(
                st.crossfade_secs,
                snap.position_secs,
                snap.duration_secs,
                false,
                self.ab_left(0.).is_some(),
                self.sleep.get() == tools::Sleep::SongEnd,
            )
        {
            // What is left of this song, which speed stretches.
            let secs = (left / f64::from(st.playback_speed.max(0.1)))
                .round()
                .clamp(1., 12.) as u32;
            drop(st);
            let next = self.queue.borrow_mut().advance_next().cloned();
            if let Some(t) = next {
                self.play_with(t, Some(secs));
                return true;
            }
        }
        false
    }

    fn announce(&self, t: &Track) {
        let s = self.s();
        s.set_next_title(t.title.as_str().into());
        s.set_next_artist(t.artists.join(", ").into());
        s.set_next_has_art(false);
        s.set_next_open(true);
        let (art, url, scale, title) = (
            self.back.art.clone(),
            t.thumbnail_url.clone().unwrap_or_default(),
            self.scale(),
            t.title.clone(),
        );
        if url.is_empty() {
            return;
        }
        self.back.rt.spawn(async move {
            let Some(px) = art
                .thumb(
                    url,
                    Shape::Tile {
                        side: 42.,
                        radius: 21.,
                    },
                    scale,
                )
                .await
            else {
                return;
            };
            on_ui(move |app| {
                if app.s().get_next_title() == title.as_str() {
                    app.s().set_next_art(Image::from_rgba8(px));
                    app.s().set_next_has_art(true);
                }
            });
        });
    }

    fn seek_by(self: &Rc<Self>, secs: f64) {
        let Some(e) = &self.back.engine else { return };
        let snap = e.snapshot();
        if snap.duration_secs > 0. {
            let to = (snap.position_secs + secs).clamp(0., snap.duration_secs);
            if secs > 0. {
                self.leave_ab(to);
            }
            self.go_to(to);
            self.watch(30);
        }
    }

    fn set_volume(self: &Rc<Self>, v: f32) {
        self.s().set_volume(v);
        if let Some(e) = &self.back.engine {
            e.set_volume(v);
            e.set_muted(v <= 0.001);
            self.set.borrow_mut().volume = v;
            self.save_soon();
        }
        self.publish();
    }

    pub fn toggle_mute(self: &Rc<Self>) {
        let was = self.s().get_volume();
        let to = if was > 0.001 {
            0.
        } else {
            self.loud.get().max(0.05)
        };
        if was > 0.001 {
            self.loud.set(was);
        }
        self.set_volume(to);
        if to == 0. {
            // The next start is as loud as before, not silent.
            self.set.borrow_mut().volume = was;
        }
    }

    /// Keeps the song, its place and the queue for the next start.
    fn keep_playback(&self) {
        let Some(store) = &self.back.playback else {
            return;
        };
        if !self.set.borrow().resume_playback {
            return;
        }
        let now = self.own_playback().unwrap_or_else(|| self.playback_now());
        if let Some(now) = now {
            let _ = store.save(&now);
        }
    }

    pub fn playback_now(&self) -> Option<SavedPlaybackState> {
        let snap = self.back.engine.as_ref()?.snapshot();
        let track = snap.current_track?;
        let q = self.queue.borrow();
        Some(SavedPlaybackState {
            track,
            // A song that was over starts anew the next time.
            position_secs: if snap.status == PlaybackStatus::Ended && !self.moved.get() {
                0.
            } else {
                snap.position_secs.max(0.)
            },
            duration_secs: snap.duration_secs.max(0.),
            queue: q.items.clone(),
            queue_index: q.current_index,
            shuffle: q.shuffle,
            repeat: q.repeat,
            playlist_id: self.queue_list.borrow().clone(),
            automatic: {
                let p = self.pass.borrow();
                let ids = q.items.iter().map(|t| &t.id);
                ids.filter(|t| p.auto.contains(*t)).cloned().collect()
            },
            saved_at: chrono::Utc::now().timestamp(),
        })
    }

    fn restore_playback(self: &Rc<Self>) {
        let Some(saved) = self
            .back
            .playback
            .as_ref()
            .filter(|_| self.set.borrow().resume_playback)
            .and_then(|p| p.load())
        else {
            return;
        };
        self.bring_back(saved);
    }

    /// The song, its place and the queue as they were, paused.
    pub fn bring_back(self: &Rc<Self>, saved: SavedPlaybackState) {
        let at = if saved.position_secs > 2. && saved.duration_secs > 2. {
            saved.position_secs.min(saved.duration_secs - 2.)
        } else {
            0.
        };
        {
            let mut q = self.queue.borrow_mut();
            let here = saved.queue.iter().position(|t| t.id == saved.track.id);
            q.current_index = saved
                .queue_index
                .filter(|i| *i < saved.queue.len())
                .or(here);
            q.items = saved.queue;
            if q.items.is_empty() {
                (q.items, q.current_index) = (vec![saved.track.clone()], Some(0));
            }
            q.set_shuffle(saved.shuffle);
            q.repeat = saved.repeat;
        }
        *self.queue_list.borrow_mut() = saved.playlist_id;
        self.came_alone(&saved.automatic);
        self.s().set_shuffle(saved.shuffle);
        self.show_repeat(saved.repeat);
        self.play(saved.track);
        if let Some(e) = &self.back.engine {
            e.set_paused(true);
            if at > 0. {
                e.seek(at);
            }
        }
    }

    fn show_repeat(&self, r: RepeatMode) {
        self.s().set_repeat(match r {
            RepeatMode::Off => 0,
            RepeatMode::All => 1,
            RepeatMode::One => 2,
        });
    }

    // ---- picture, accent, backdrop ----

    /// Draws the picture again for another size or look.
    pub fn redo_art(self: &Rc<Self>) {
        let track = self.art_track.borrow().clone();
        match track {
            Some(t) => self.show_art(&t),
            None => self.rebuild_backdrop(false),
        }
    }

    /// Without a picture; the one of the song before must not stay.
    fn no_art(self: &Rc<Self>) {
        self.art_for.borrow_mut().clear();
        self.s().set_has_art(false);
        self.s().set_art(Image::default());
        self.s().set_mini_art(Image::default());
        *self.jacket.borrow_mut() = None;
        self.rebuild_backdrop(true);
    }

    fn show_art(self: &Rc<Self>, track: &Track) {
        let url = track.thumbnail_url.clone().unwrap_or_default();
        // The same picture in another size does not fade in again.
        let again = *self.art_for.borrow() == track.id;
        let turn = self.art_turn.get().wrapping_add(1);
        self.art_turn.set(turn);
        *self.art_track.borrow_mut() = Some(track.clone());
        if url.is_empty() {
            self.art_missing.set(false);
            self.no_art();
            return;
        }
        self.art_missing.set(false);
        let (w, wh) = self.win();
        let scale = self.scale();
        let (theater, mini) = (
            self.s().get_theater(),
            if self.s().get_mini() { 72. } else { 46. },
        );
        // In the theater the height is given, otherwise the width.
        let tall = if wh <= 760. {
            (wh * 0.27).min(420.)
        } else if wh <= 900. {
            (wh * 0.34).min(480.)
        } else {
            (wh * 0.44).min(600.)
        } - 22.;
        let inner = w - if w <= 900. { 66. } else { 228. } - 72.;
        let side = (inner * 0.42).clamp(280., 640.) - 22.;
        let art = self.back.art.patient();
        let id = track.id.clone();
        let (light, flat, ..) = self.back_look.get();
        let flat = flat.then_some(light);
        self.back.rt.spawn(async move {
            // What the list already has comes first, the sharp one replaces it.
            let mut found = again;
            let sharp = art::large(&url, ((side * scale) as u32).clamp(544, 1200));
            let first = art.at_hand(&url, Shape::Strip { radius: 0. }, scale);
            for (fresh, urls) in [(true, vec![first]), (false, sharp)] {
                if fresh && again {
                    continue;
                }
                let Some(img) = art.picture(&urls).await else {
                    continue;
                };
                found = true;
                let id = id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let aspect = img.width() as f32 / img.height() as f32;
                    let (side, h) = if theater {
                        ((tall + 22.) * aspect - 22., tall)
                    } else {
                        (side, (side + 22.) / aspect - 22.)
                    };
                    let big = backdrop::rounded(
                        &img,
                        (side.round() * scale) as u32,
                        (h.round() * scale) as u32,
                        16. * scale,
                    );
                    let shadow = backdrop::frame_shadow(side + 22., h + 22., flat);
                    let small = backdrop::rounded(
                        &img,
                        (mini * scale) as u32,
                        (mini * scale) as u32,
                        (if mini > 46. { 14. } else { 10. }) * scale,
                    );
                    let mut jacket = art::cropped(&img);
                    if jacket.width() > 320 {
                        let h = 320 * jacket.height() / jacket.width();
                        jacket = image::imageops::resize(
                            &jacket,
                            320,
                            h,
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    let accent = backdrop::accent(&jacket);
                    on_ui(move |app| {
                        if app.art_turn.get() != turn {
                            return;
                        }
                        *app.art_for.borrow_mut() = id;
                        let s = app.s();
                        s.set_art(Image::from_rgba8(big));
                        // A video's frame has its own shape.
                        match s.get_has_video() {
                            true => app.video_shadow(),
                            false => s.set_art_shadow(Image::from_rgba8(shadow)),
                        }
                        s.set_mini_art(Image::from_rgba8(small));
                        s.set_art_aspect(aspect);
                        s.set_has_art(true);
                        if fresh {
                            s.set_art_in(0.);
                            app.anim.borrow_mut().art_at = Some(Instant::now());
                        }
                        if let Some(c) = accent {
                            app.aim_accent(c);
                        }
                        *app.jacket.borrow_mut() = Some(Arc::new(jacket));
                        app.rebuild_backdrop(true);
                    });
                })
                .await;
            }
            if !found {
                on_ui(move |app| {
                    if app.art_turn.get() == turn {
                        app.art_missing.set(true);
                        app.no_art();
                    }
                });
            }
        });
    }

    /// The colour of the setting, if there is one, stays whatever the picture is.
    fn aim_accent(self: &Rc<Self>, to: [u8; 3]) {
        let to = settings::hex(&self.set.borrow().accent_color).unwrap_or(to);
        let mut a = self.anim.borrow_mut();
        if a.accent_to == to {
            return;
        }
        a.accent_from = a.accent_now;
        a.accent_to = to;
        a.accent_at = Some(Instant::now());
        drop(a);
        self.animate();
    }

    fn set_accent(&self, c: [u8; 3]) {
        self.s()
            .set_accent(slint::Color::from_rgb_u8(c[0], c[1], c[2]));
        let st = self.set.borrow();
        let look = self.viz_look.borrow().wave;
        let (c, gaming) = match st.viz_color_mode {
            VizColorMode::Accent => (c, false),
            VizColorMode::Custom => (st.viz_custom_color, false),
            VizColorMode::Gaming => (
                viz::gaming(self.start.elapsed().as_secs_f32() * 1000.),
                true,
            ),
        };
        self.s()
            .set_bar_ground(slint::Color::from_rgb_u8(c[0], c[1], c[2]));
        let inks = viz::colors(c, self.s().get_light(), look, gaming, st.viz_intensity);
        self.stage.borrow_mut().inks(inks, c);
        let bars: Vec<slint::Color> = inks
            .into_iter()
            .map(|(r, g, b, a)| {
                slint::Color::from_argb_f32(a, r as f32 / 255., g as f32 / 255., b as f32 / 255.)
            })
            .collect();
        self.s().set_bar_colors(ModelRc::new(VecModel::from(bars)));
    }

    fn rebuild_backdrop(self: &Rc<Self>, fade: bool) {
        let (light, flat, blur, opacity) = self.back_look.get();
        if flat {
            let s = self.s();
            s.set_old_back(Image::default());
            s.set_old_glass(Image::default());
            s.set_back(Image::default());
            s.set_back_glass(Image::default());
            s.set_back_fade(1.);
            return;
        }
        let jacket = self.jacket.borrow().clone();
        let accent = self.anim.borrow().accent_to;
        let win = self.win();
        let style = backdrop::Style {
            light,
            flat,
            blur: blur as f32 / 100.,
            opacity: opacity as f32 / 100.,
        };
        self.back.rt.spawn_blocking(move || {
            let (plain, glass) = backdrop::build(jacket.as_deref(), accent, win, style);
            on_ui(move |app| {
                let s = app.s();
                if fade {
                    s.set_old_back(s.get_back());
                    s.set_old_glass(s.get_back_glass());
                    s.set_back_fade(0.);
                    app.anim.borrow_mut().fade_at = Some(Instant::now());
                }
                s.set_back(Image::from_rgba8(plain));
                s.set_back_glass(Image::from_rgba8(glass));
                app.animate();
            });
        });
    }

    // ---- motion ----

    /// Starts the frame timer if anything moves; `frame` stops it again.
    fn animate(self: &Rc<Self>) {
        // Nothing moves where nobody can see it.
        if self.hidden.get() || self.frames.running() && self.frames.interval() == FRAME {
            return;
        }
        self.anim.borrow_mut().last = Instant::now() - FRAME;
        self.run_frames(FRAME);
    }

    fn run_frames(self: &Rc<Self>, every: Duration) {
        let me = self.clone();
        self.frames
            .start(TimerMode::Repeated, every, move || me.frame());
    }

    fn frame(self: &Rc<Self>) {
        let now = Instant::now();
        let s = self.s();
        let mut a = self.anim.borrow_mut();
        let dt = now - a.last;
        a.last = now;
        let mut moving = false;
        if let Some(t0) = a.accent_at {
            let t = ((now - t0).as_secs_f32() / 1.4).min(1.);
            let e = ease_in_out(t);
            a.accent_now = std::array::from_fn(|i| {
                (a.accent_from[i] as f32 + (a.accent_to[i] as f32 - a.accent_from[i] as f32) * e)
                    .round() as u8
            });
            self.set_accent(a.accent_now);
            if t >= 1. {
                a.accent_at = None;
            }
            moving = true;
        }
        if let Some(t0) = a.fade_at {
            let t = ((now - t0).as_secs_f32() / 1.1).min(1.);
            s.set_back_fade(ease_in_out(t));
            if t >= 1. {
                a.fade_at = None;
                s.set_old_back(Image::default());
                s.set_old_glass(Image::default());
            }
            moving = true;
        }
        if let Some(t0) = a.art_at {
            let t = ((now - t0).as_secs_f32() / 0.8).min(1.);
            s.set_art_in(1. - (1. - t).powi(5));
            if t >= 1. {
                a.art_at = None;
            }
            moving = true;
        }
        let others = moving;
        let playing = s.get_playing() && s.get_status() == "再生中" || self.fixed_viz;
        let wanted = {
            let st = self.set.borrow();
            st.visualizer_enabled && !st.lightweight_mode && !s.get_film()
        };
        if wanted && s.get_expanded() && !s.get_closing() && (playing || self.viz_on.get()) {
            self.viz_on.set(true);
            moving = true;
            // The wandering colour is renewed about eight times a second.
            let hue = (now - self.start).as_millis() as u32 / 120;
            if self.set.borrow().viz_color_mode == VizColorMode::Gaming && a.hue != hue {
                a.hue = hue;
                self.set_accent(a.accent_now);
            }
            let ms = (now - self.start).as_secs_f32() * 1000.;
            if playing && now - a.last_bands >= Duration::from_millis(33) {
                a.last_bands = now;
                let bands = if self.fixed_viz {
                    Some(std::array::from_fn(|i| {
                        (0.55 * (-(i as f32) / 16.).exp() * (0.75 + 0.25 * (i as f32 * 0.9).sin()))
                            .max(0.)
                    }))
                } else {
                    self.back
                        .engine
                        .as_ref()
                        .and_then(|e| e.poll_viz_bands())
                        .map(|b| b.0)
                };
                if let Some(b) = bands {
                    self.viz.borrow_mut().push(b, ms);
                }
            }
            let (w, h) = self.win();
            let (w, h) = if s.get_theater() {
                (w, h + 48.)
            } else {
                (w - s.get_side(), h)
            };
            let look = self.viz_look.borrow();
            let all = viz::alpha(self.set.borrow().viz_intensity, s.get_light(), look.wave);
            let past = dt.as_secs_f32() * 1000.;
            let f = self
                .viz
                .borrow_mut()
                .step(&look, ms, past, w, h - 48., playing);
            self.connect_card();
            if self.stage.borrow().broken {
                self.outline(&f, h - 48., all);
            } else {
                let mut stage = self.stage.borrow_mut();
                stage.light = s.get_light();
                let heights = (s.get_viz_high(), s.get_viz_top());
                stage.show(&f, (w, h - 48.), self.scale(), all, heights);
                self.ui.window().request_redraw();
            }
            if f.settled {
                self.viz_on.set(false);
            }
        } else if self.viz_on.replace(false) {
            *self.viz.borrow_mut() = viz::Viz::new();
            self.stage.borrow_mut().over = true;
            s.set_bars("".into());
            s.set_floor_alpha(0.);
            s.set_motes(ModelRc::default());
            self.ui.window().request_redraw();
        }
        let eq = playing && (s.get_panel() == "queue" || !s.get_expanded() && self.row_playing());
        if eq && !moving {
            a.eq_step += 1;
            let h = eq::heights(a.eq_step);
            s.set_eq(ModelRc::new(VecModel::from(h)));
        }
        drop(a);
        if moving && !others && playing && s.get_has_video() && self.video.borrow().is_some() {
            self.frames.stop();
        }
        if !moving {
            if !eq {
                self.frames.stop();
            } else if self.frames.interval() != EQ_STEP {
                self.run_frames(EQ_STEP);
            }
        }
    }

    /// The bars as Slint draws them itself, where the graphics card cannot be asked.
    fn outline(&self, f: &viz::Frame, h: f32, all: f32) {
        let s = self.s();
        let [first, second, third] = viz::outlines(f, h);
        if f.wave.is_some() {
            s.set_wave_back(first.into());
            s.set_wave_middle(second.into());
            s.set_bars(third.into());
        } else {
            s.set_bars(first.into());
        }
        s.set_floor_alpha(f.floor * all);
        let motes = f.motes.iter().map(|&(x, y, r, alpha)| Mote {
            x,
            y,
            r,
            alpha: alpha * all,
        });
        let model = s.get_motes();
        match model.as_any().downcast_ref::<VecModel<Mote>>() {
            Some(m) if m.row_count() == motes.len() => {
                motes.enumerate().for_each(|(i, v)| m.set_row_data(i, v))
            }
            _ => s.set_motes(ModelRc::new(VecModel::from_iter(motes))),
        }
    }

    fn row_playing(&self) -> bool {
        let id = self.s().get_id();
        let list = if self.s().get_view() == "home" {
            &self.sections
        } else {
            &self.page
        };
        list.iter().any(|s| s.rows.iter().any(|r| r.id == id))
    }

    fn tick_clock(self: &Rc<Self>) {
        let now = chrono::Local::now();
        let day = ["日", "月", "火", "水", "木", "金", "土"]
            [chrono::Datelike::weekday(&now).num_days_from_sunday() as usize];
        self.s().set_clock(now.format("%H:%M").to_string().into());
        self.s()
            .set_date(format!("{}({day})", now.format("%-m月%-d日")).into());
        if self.s().get_expanded() {
            let me = self.clone();
            let left = 60 - chrono::Timelike::second(&now) as u64;
            self.clock.start(
                TimerMode::SingleShot,
                Duration::from_secs(left),
                move || me.tick_clock(),
            );
        }
    }

    /// A key outside of text fields, by the names the settings use.
    fn key(self: &Rc<Self>, text: &str, held: bool) -> bool {
        let Some(name) = key_name(text) else {
            return false;
        };
        // Held down, only what makes sense many times is repeated.
        if held && !name.starts_with("Arrow") && !matches!(name.as_str(), "j" | "l") {
            return true;
        }
        self.shortcut(&name)
    }

    /// One line about the state, for tests.
    fn log(&self) {
        let s = self.s();
        let snap = self.back.engine.as_ref().map(|e| e.snapshot());
        eprintln!(
            "[{:>6}ms] {:?} pos {:.1}/{:.1} id {} title {:?} shown {:?} {} expanded {} scroll {:.0} sections {} queue {:?}/{} view {}/{} page {} panel {:?} line {} volume {:.2} underruns {} frames-timer {} ab {:?} sleep {:?} speed {} notice {:?} signed-in {} version {}",
            self.start.elapsed().as_millis(),
            snap.as_ref().map(|s| &s.status),
            snap.as_ref().map_or(0., |s| s.position_secs),
            snap.as_ref().map_or(0., |s| s.duration_secs),
            s.get_id(), s.get_title(), s.get_cur_time(), s.get_status(), s.get_expanded(), s.get_scroll_y(),
            self.sections.row_count(), self.queue.borrow().current_index, self.queue.borrow().items.len(),
            s.get_view(), s.get_page_title(), self.page.iter().map(|s| format!("{}:{}+{} ", s.title, s.rows.row_count(), s.cards.row_count())).collect::<String>(), s.get_panel(), s.get_lyric_now(),
            s.get_volume(), snap.as_ref().map_or(0, |s| s.underrun_count), self.frames.running(),
            s.get_ab_words(), s.get_sleep_words(), s.get_speed_words(), s.get_notice(), self.back.client().is_some(), outside::VERSION,
        );
    }

    fn connect(self: &Rc<Self>) {
        let s = self.s();
        macro_rules! on {
            ($f:ident, |$me:ident $(, $a:ident)*| $body:expr) => {{ let $me = self.clone(); s.$f(move |$($a),*| $body); }};
        }
        on!(on_open, |me, item| me.open(item));
        on!(on_play_card, |me, item| if let Some(v) = me.known(&item) {
            me.play_card(&v, false)
        });
        on!(on_rest, |me, item, on| me.rest_on(&item, on));
        on!(on_toggle, |me| me.toggle());
        on!(on_next, |me| me.step_queue(true));
        on!(on_prev, |me| {
            match &me.back.engine {
                Some(e) if e.snapshot().position_secs > 3. => {
                    me.go_to(0.);
                    me.watch(30)
                }
                _ => me.step_queue(false),
            }
        });
        on!(on_toggle_shuffle, |me| {
            let on = !me.s().get_shuffle();
            if me.asks_host(Command::Shuffle { on }) {
                return;
            }
            me.queue.borrow_mut().set_shuffle(on);
            me.s().set_shuffle(on);
            me.publish();
        });
        on!(on_cycle_repeat, |me| {
            let mode = me.queue.borrow().repeat.next();
            if me.asks_host(Command::Repeat { mode }) {
                return;
            }
            let mut q = me.queue.borrow_mut();
            q.repeat = q.repeat.next();
            me.show_repeat(q.repeat);
            drop(q);
            me.publish();
        });
        on!(on_toggle_video, |me| me.toggle_video());
        on!(on_video_near, |me| me.video_near());
        on!(on_seek_start, |me| {
            let was = me.s().get_playing();
            me.seeking.set(Some(was));
            if let (Some(e), true) = (&me.back.engine, was && !me.is_guest()) {
                e.set_paused(true);
            }
        });
        on!(on_seek, |me, at| {
            let was = me.seeking.take().unwrap_or(false);
            if let Some(e) = &me.back.engine {
                let d = e.snapshot().duration_secs;
                if d > 0. {
                    me.leave_ab(at as f64 * d);
                    me.go_to(at as f64 * d);
                }
                if was && !me.is_guest() {
                    e.set_paused(false);
                }
            }
            me.watch(60);
        });
        on!(on_set_volume, |me, v| me.set_volume(v));
        on!(on_toggle_mute, |me| me.toggle_mute());
        on!(on_toggle_like, |me| me.toggle_like());
        on!(on_key_change, |me, id, what| me.change_key(&id, &what));
        on!(on_key_take, |me, text, more| me.take_key(&text, more));
        on!(on_key, |me, text, held| me.key(&text, held));
        on!(on_set_click, |me, id| {
            // First the field being typed into is left, which hands over its text.
            me.ui.invoke_blur();
            let me = me.clone();
            Timer::single_shot(Duration::from_millis(1), move || me.set_click(&id));
        });
        on!(on_set_slide, |me, id, at| me.set_slide(&id, at));
        on!(on_set_text, |me, id, text| me.set_text(&id, &text));
        on!(on_leave_field, |me| me.ui.invoke_blur());
        on!(on_open_choice, |me, id, x, y, w, h| me
            .open_choice(&id, x, y, w, h));
        on!(on_pick_choice, |me, i| me.pick_choice(i as usize));
        on!(on_pick_hex, |me, t| me.pick_hex(&t));
        on!(on_close_choice, |me| me.close_choice());
        on!(on_more, |me, what| me.more(&what));
        on!(on_sleep_tick, |me| me.show_sleep());
        on!(on_set_pitch, |me, v| me.set_pitch(v));
        on!(on_set_formant, |me, on| me.set_formant(on));
        on!(on_set_sleep, |me, m| me.set_sleep(m));
        on!(on_open_artist, |me| me.open_artist());
        on!(on_open_album, |me| me.open_album());
        on!(on_add_current, |me| me.add_current());
        on!(on_toggle_pin, |me| me
            .change(|s| s.mini_always_on_top ^= true));
        on!(on_toggle_panel_pin, |me| me
            .change(|s| s.panel_pinned ^= true));
        on!(on_modal_gone, |me| {
            me.s().set_modal_back(Image::default());
            me.close_choice();
            me.ui.invoke_blur();
            me.end_pairing();
            me.lounge_window_gone();
        });
        on!(on_where_to, |me, phone| me.where_to(phone));
        on!(on_pair_again, |me| me.meet_phone());
        on!(on_lounge_window, |me| me.show_lounge_window());
        on!(on_lounge_invite, |me| me.open_lounge());
        on!(on_lounge_join, |me| me.join_lounge());
        on!(on_lounge_copy, |me, anew| me.copy_invite(anew));
        on!(on_lounge_answer, |me, yes| me.answer_guest(yes));
        on!(on_lounge_switch, |me, i| me.switch_lounge(i));
        on!(on_lounge_send_away, |me, n| me.send_away(n));
        on!(on_lounge_leave, |me| me.end_lounge());
        on!(on_lounge_choose, |me| me.choose_lists());
        on!(on_lounge_pick, |me, i| me.pick_lounge_list(i as usize));
        on!(on_lounge_add_lists, |me| me.add_lists());
        on!(on_fold_lists, |me| me.change(|s| s
            .sidebar_playlists_collapsed =
            !s.sidebar_playlists_collapsed));
        on!(on_open_list, |me, i| me.open_list(i as usize));
        on!(on_new_list, |me, with| me.ask_new(with));
        on!(on_form_place, |me, here| me.set_form_place(here));
        on!(on_manage_list, |me| me.ask_manage());
        on!(on_save_list, |me| me.save_shown());
        on!(on_share_by, |me, way| me.share_by(&way));
        on!(on_drop_card, |me| me.drop_card());
        on!(on_save_picks, |me| me.save_picks());
        on!(on_undo, |me| me.undo_drop());
        on!(on_pick_list, |me, i| me.pick_list(i as usize));
        on!(on_form_go, |me| me.form_go());
        on!(on_form_delete, |me| me.form_delete());
        on!(on_modal_yes, |me| me.modal_yes());
        on!(on_set_range, |me, k| me.set_range(&k));
        on!(on_drop_played, |me, item| me.drop_played(&item.id));
        on!(on_clear_stats, |me| me.ask_clear_stats());
        on!(on_stat_track, |me, i| me.play_top(i as usize));
        on!(on_stat_artist, |me, i| me.search_top(i as usize));
        let me = self.clone();
        self.ui.on_system_changed(move || {
            let me = me.clone();
            Timer::single_shot(Duration::ZERO, move || me.apply_settings());
        });
        on!(on_time_at, |me, at| {
            let text = me.s().get_dur_time();
            let total = text
                .split(':')
                .fold(0., |a, p| a * 60. + p.parse::<f64>().unwrap_or(0.));
            SharedString::from(fmt_secs(total * at as f64))
        });
        on!(on_want_items, |me, page, i, cards, first, count| {
            if page == 1 && i == 0 && !cards {
                me.page_seen
                    .set((first.max(0) as usize, count.max(0) as usize));
            }
            // Asked for while the list is being built; it is changed after that.
            let me = me.clone();
            Timer::single_shot(Duration::ZERO, move || {
                let (page, i) = (page == 1, i as usize);
                me.want(
                    if cards {
                        ModelKey::Cards(page, i)
                    } else {
                        ModelKey::Rows(page, i)
                    },
                    first.max(0) as usize,
                    count.max(0) as usize,
                );
            });
        });
        on!(on_want_backs, |me| me.want_backs());
        on!(on_want_queue, |me, first, count| {
            me.queue_seen
                .set((first.max(0) as usize, count.max(0) as usize));
            let me = me.clone();
            Timer::single_shot(Duration::ZERO, move || {
                me.want(
                    ModelKey::Queue,
                    first.max(0) as usize,
                    count.max(0) as usize,
                )
            });
        });
        on!(on_go, |me, name| me.go_name(&name));
        on!(on_go_back, |me| me.go_back());
        on!(on_go_forward, |me| me.go_forward());
        on!(on_query_edited, |me| me.query_edited());
        on!(on_query_focus, |me, on| me.query_focus(on));
        on!(on_submit, |me| me.submit());
        on!(on_clear_query, |me| {
            me.s().set_query("".into());
            me.suggest();
        });
        on!(on_set_filter, |me, f| me.set_filter(&f));
        on!(on_pick_suggest, |me, i| me.pick_suggest(i as usize));
        on!(on_drop_suggest, |me, i| me.drop_suggest(i as usize));
        on!(on_clear_recent, |me| me.clear_recent());
        on!(on_move_suggest, |me, by| me.move_suggest(by));
        on!(on_hide_suggest, |me| {
            let was = me.s().get_suggest_open();
            me.hide_suggest();
            if !was {
                me.ui.invoke_blur();
            }
        });
        on!(on_choose, |me, item, range| me.choose(item, range));
        on!(on_choose_all, |me| me.choose_all());
        on!(on_choose_none, |me| me.choose_none());
        on!(on_chosen_do, |me, what| me.chosen_do(&what));
        on!(on_move_song, |me, item, from, to| me.move_song(
            &item.place,
            from as usize,
            to as usize
        ));
        on!(on_sift, |me, q| me.sift_by(Some(q.into()), None));
        on!(on_play_page, |me, shuffle| me.play_page(shuffle));
        on!(on_set_chip, |me, k| me.set_chip(&k));
        on!(on_empty_clicked, |me| me.empty_clicked());
        on!(on_open_menu, |me, item, index, x, y| me
            .open_menu(&item, index, x, y));
        on!(on_pick_menu, |me, i| me.pick_menu(i as usize));
        on!(on_open_part, |me, p| me.open_value(
            &json!({ "kind": p.kind.as_str(), "id": p.id.as_str(), "title": p.text.as_str() })
        ));
        on!(on_toast_clicked, |me| {
            let action = std::mem::take(&mut *me.toast_action.borrow_mut());
            me.s().set_toast_open(false);
            match action {
                pages::ToastAction::Dismiss => {}
                pages::ToastAction::Player => me.s().invoke_show_player(),
                pages::ToastAction::Settings(group) => me.open_settings_group(group),
                pages::ToastAction::RestartUpdate => me.update_restart(),
            }
        });
        on!(on_open_panel, |me, k| me.open_panel(&k));
        on!(on_close_panel, |me| me.close_panel());
        on!(on_queue_play, |me, i| me.play_at(i as usize));
        on!(on_queue_move, |me, from, to| me
            .queue_move(from as usize, to as usize));
        on!(on_queue_remove, |me, i| me.queue_remove(i as usize));
        on!(on_queue_clear, |me| me.queue_clear());
        on!(on_open_passed, |me| me.open_passed());
        on!(on_take_back, |me, i| me.take_back(i as usize));
        on!(on_reveal_hidden, |me| me.reveal_hidden());
        on!(on_lyric_seek, |me, i| me.lyric_seek(i as usize));
        on!(on_lyric_shift, |me, by| me.lyric_shift(by));
        on!(on_lyric_copy, |me| me.lyric_copy());
        on!(on_lyric_retry, |me| me.show_lyrics());
        on!(on_lyric_back, |me| me.show_lyrics());
        on!(on_lyric_search, |me| me.lyric_search());
        on!(on_lyric_find, |me| me.lyric_find());
        on!(on_lyric_pick, |me, i| me.lyric_pick(i as usize));
        // A press beside an open panel closes it and still does what it does; the side
        // buttons of a mouse go back and forward.
        let me = self.clone();
        let at = Cell::new((0f32, 0f32));
        self.ui.window().on_winit_window_event(move |w, e| {
            use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
            match e {
                WindowEvent::CursorMoved { position, .. } => {
                    let p = position.to_logical::<f32>(w.scale_factor() as f64);
                    // Some systems tell of a pointer that has not moved.
                    if at.replace((p.x, p.y)) != (p.x, p.y) {
                        me.wake();
                    }
                }
                WindowEvent::CursorLeft { .. } if !me.pressing.get() => me.sleep_tools(),
                WindowEvent::Touch(_) => me.wake(),
                WindowEvent::Occluded(all) => {
                    me.covered.set(*all);
                    me.picture_due();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    ..
                } => {
                    me.pressing.set(false);
                    me.wake();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button,
                    ..
                } => {
                    me.pressing.set(true);
                    me.wake();
                    match button {
                        MouseButton::Back => me.go_back(),
                        MouseButton::Forward => me.go_forward(),
                        _ => me.pressed_at(at.get().0, at.get().1),
                    }
                }
                _ => {}
            }
            slint::winit_030::EventResult::Propagate
        });
        on!(on_scrolled, |me, y, max| if max - y < 600. {
            me.fetch_more()
        });
        on!(on_expanded_changed, |me| {
            me.tick_clock();
            me.animate();
            me.wake();
            me.look_for_clip();
            me.picture_due();
        });
        on!(on_shape_changed, |me| {
            if me.s().get_has_video() {
                me.video_shadow();
            }
            me.redo_art();
            me.picture_due();
            me.fit_video();
        });
        on!(on_reload, |me| me.fetch_home());
        on!(on_drag_window, |me| {
            me.ui.window().with_winit_window(|w| {
                let _ = w.drag_window();
            });
        });
        on!(on_minimize, |me| me.ui.window().set_minimized(true));
        on!(on_maximize, |me| {
            let w = me.ui.window();
            w.set_maximized(!w.is_maximized());
        });
        on!(on_close, |me| me.close_window());
        let me = self.clone();
        self.ui.window().on_close_requested(move || {
            me.close_window();
            slint::CloseRequestResponse::KeepWindowShown
        });
        on!(on_splash_done, |me| me.end_splash());
        let me = self.clone();
        self.ui.on_resized(move || {
            let app = me.clone();
            me.resize.start(
                TimerMode::SingleShot,
                Duration::from_millis(120),
                move || {
                    app.redo_art();
                    app.fit_video();
                },
            );
        });
    }
}

/// Names a list in a way that can travel to another thread and back. The flag is
/// set for the lists of the open page, as against those of the home page.
#[derive(Clone, Copy, PartialEq)]
enum ModelKey {
    Quick,
    Cards(bool, usize),
    Rows(bool, usize),
    Queue,
    /// The songs that were passed over, below the queue.
    Passed,
    Suggest,
    TopTracks,
    TopArtists,
    /// Playlists in the sidebar and in the window to choose one.
    Side,
    Picks,
    /// The versions of a song without its singing.
    Backs,
}

impl ModelKey {
    fn section(self, app: &App) -> Option<Section> {
        match self {
            Self::Cards(page, i) | Self::Rows(page, i) => {
                if page { &app.page } else { &app.sections }.row_data(i)
            }
            _ => None,
        }
    }
    fn find(self, app: &App) -> Option<ModelRc<Item>> {
        match self {
            Self::Quick => Some(ModelRc::from(
                app.quick.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Queue => Some(ModelRc::from(
                app.queue_items.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Passed => Some(ModelRc::from(
                app.passed_items.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Side => Some(ModelRc::from(
                app.side_lists.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Picks => Some(ModelRc::from(
                app.picks.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Backs => Some(ModelRc::from(
                app.backs.clone() as Rc<dyn Model<Data = Item>>
            )),
            Self::Cards(..) => self.section(app).map(|s| s.cards),
            Self::Rows(..) => self.section(app).map(|s| s.rows),
            Self::Suggest | Self::TopTracks | Self::TopArtists => None,
        }
    }
}

fn stars() -> Vec<Star> {
    let mut seed = 42u64;
    let mut rand = || {
        seed = (seed * 1664525 + 1013904223) % (1 << 32);
        seed as f32 / (1u64 << 32) as f32
    };
    (0..56)
        .map(|_| Star {
            size: if rand() < 0.85 { 1.5 } else { 2.6 },
            x: rand(),
            y: rand(),
            alpha: 0.12 + rand() * 0.45,
        })
        .collect()
}

/// How long the home page of last time is good enough to start with, as in the versions before 0.3.
const HOME_KEPT_MS: u64 = 7 * 24 * 60 * 60_000;

/// The folders the versions before 0.3 used: settings, login and history go on as they are.
fn folders() -> (PathBuf, PathBuf) {
    let own = |base: Option<PathBuf>| {
        base.unwrap_or_else(std::env::temp_dir)
            .join("lunar-light-music")
    };
    (own(dirs::config_dir()), own(dirs::cache_dir()))
}

/// A key by the name the settings use. Keys that only change others have none.
fn key_name(text: &str) -> Option<String> {
    use slint::platform::Key;
    let is = |k: &Key| SharedString::from(*k) == text;
    if text.is_empty()
        || [
            Key::Shift,
            Key::ShiftR,
            Key::Control,
            Key::ControlR,
            Key::Alt,
            Key::AltGr,
            Key::Meta,
            Key::MetaR,
            Key::CapsLock,
            Key::Tab,
            Key::Backtab,
        ]
        .iter()
        .any(is)
    {
        return None;
    }
    let named = [
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::Return, "Enter"),
        (Key::Escape, "Escape"),
        (Key::Space, "Space"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Delete"),
        (Key::Insert, "Insert"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
    ];
    if let Some((_, n)) = named.iter().find(|(k, _)| is(k)) {
        return Some(n.to_string());
    }
    // What is left of the private characters are F1 and its like.
    match text.chars().next()? {
        '\u{e000}'..='\u{f8ff}' => Some("F".into()),
        c if c.is_control() => None,
        _ => Some(text.to_lowercase()),
    }
}

fn main() {
    memory::set_up();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |n: &str| args.iter().any(|a| a == n);
    let value = |n: &str| {
        args.iter()
            .position(|a| a == n)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let demo = value("--demo");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(6)
        .enable_all()
        .build()
        .expect("runtime");
    let (dir, cached) = folders();
    let (settings, auth) = if demo.is_some() {
        (None, None)
    } else {
        (
            Some(SettingsStore::with_path(dir.join("settings.json"))),
            Some(AuthStore::with_dir(dir.clone())),
        )
    };
    let mut set = settings
        .as_ref()
        .zip(auth.as_ref())
        .map(|(s, a)| s.load_with_secrets(a))
        .unwrap_or_default();
    if let Some(Value::Object(some)) = value("--set").and_then(|v| serde_json::from_str(&v).ok()) {
        // For tests: some settings by the names in settings.json.
        let mut all = json!(set);
        some.into_iter().for_each(|(k, v)| all[k] = v);
        set = serde_json::from_value(all).expect("--set");
    }
    if flag("--light") {
        set.theme = llm_core::ThemeMode::Light;
    }
    if demo.is_none() && !rt.block_on(single::first()).unwrap_or(true) {
        return;
    }
    let back = Arc::new(if demo.is_some() {
        Back {
            rt: rt.handle().clone(),
            engine: None,
            ytm: None,
            db: None,
            own_lists: LocalLists::in_memory().ok(),
            home: None,
            searches_file: None,
            picked_lyrics: None,
            update: Default::default(),
            settings: None,
            auth: None,
            playback: None,
            cache: None,
            resolver: None,
            direct: None,
            login_profile: None,
            login: Default::default(),
            downloads: Default::default(),
            say: Default::default(),
            changed: Default::default(),
            speed_bits: Default::default(),
            tray_there: Default::default(),
            art: Art::new(None),
        }
    } else {
        let own = Arc::new(YtDlpResolver::with_cookies(None));
        // Clones share the cookies that a login sets.
        let direct = Arc::new(
            DirectResolver::new(rt.handle().clone(), (*own).clone())
                .keeping(cached.join("song_visitor")),
        );
        let first = direct.clone();
        rt.spawn(async move { first.warm_up().await });
        let resolver: Arc<dyn AudioSourceResolver> = direct.clone();
        let cache = DiskLruCache::with_dir(cached.join("audio"), set.audio_cache_max_mb << 20)
            .ok()
            .map(Arc::new);
        let engine = match &cache {
            Some(c) => AudioEngine::with_cache(rt.handle().clone(), resolver, c.clone()),
            None => AudioEngine::new(rt.handle().clone(), resolver),
        };
        let ytm = YtmClient::with_storage_dir(cached.join("youtube")).ok();
        if let Some(y) = &ytm {
            y.keep_visitor(rt.handle(), cached.join("visitor_id"));
        }
        let thumbs = ImageDiskCache::with_dir(cached.join("thumbs"), 64 << 20)
            .ok()
            .map(Arc::new);
        Back {
            rt: rt.handle().clone(),
            engine: Some(engine),
            ytm,
            db: SqliteStore::with_path(dir.join("lunar.db")).ok(),
            own_lists: LocalLists::open(&dir.join("playlists.db"))
                .inspect_err(|e| eprintln!("playlists: {e}"))
                .ok(),
            home: Some(HomeCacheStore::with_path(cached.join("home.json"))),
            picked_lyrics: Some(cached.join("lyrics").join("picked")),
            update: Default::default(),
            searches_file: Some(dir.join("searches.json")),
            playback: Some(PlaybackStateStore::with_path(
                dir.join("playback-state.json"),
            )),
            settings,
            auth,
            cache,
            resolver: Some(own),
            direct: Some(direct),
            login_profile: Some(dir.join("webview-auth-profile")),
            login: Default::default(),
            downloads: Default::default(),
            say: Default::default(),
            changed: Default::default(),
            speed_bits: Default::default(),
            tray_there: Default::default(),
            art: Art::new(thumbs),
        }
    });

    let ui = Main::new().expect("window");
    let fonts = if cfg!(target_os = "macos") {
        Some(["Hiragino Sans", "Hiragino Sans", "Menlo"])
    } else if cfg!(windows) {
        Some(["Segoe UI", "Yu Gothic UI", "Consolas"])
    } else {
        None
    };
    if let Some([all, japanese, fixed]) = fonts {
        let s = ui.global::<S>();
        s.set_font(all.into());
        s.set_font_jp(japanese.into());
        s.set_font_mono(fixed.into());
    }
    if let Some((w, h)) = value("--size").and_then(|s| {
        s.split_once('x')
            .map(|(w, h)| (w.parse().unwrap_or(1180.), h.parse().unwrap_or(760.)))
    }) {
        ui.window().set_size(slint::LogicalSize::new(w, h));
    }
    let start = [167, 139, 250];
    let app = Rc::new(App {
        ui,
        video: Default::default(),
        video_ready: Cell::new(false),
        video_size: Cell::new((0, 0)),
        next_video: Default::default(),
        video_fit: Timer::default(),
        clip: RefCell::default(),
        clips: RefCell::default(),
        looking: RefCell::default(),
        prefer_video: Cell::new(false),
        covered: Cell::new(false),
        rest: Timer::default(),
        pressing: Cell::new(false),
        back,
        start: Instant::now(),
        queue: RefCell::new(QueueState::new()),
        radio: Cell::new(0),
        pass: RefCell::default(),
        passed_items: Rc::new(VecModel::default()),
        asked_on: RefCell::new(None),
        items: RefCell::default(),
        quick: Rc::new(VecModel::default()),
        sections: Rc::new(VecModel::default()),
        page: Rc::new(VecModel::default()),
        duo: Rc::new(VecModel::default()),
        backs: Rc::new(VecModel::default()),
        page_items: RefCell::default(),
        sift: RefCell::default(),
        choice: RefCell::default(),
        page_seen: Cell::default(),
        pages: RefCell::default(),
        menu: RefCell::new((Value::Null, -1, vec![])),
        suggests: Rc::new(VecModel::default()),
        suggest_items: RefCell::default(),
        suggest_turn: Cell::new(0),
        suggest_timer: Timer::default(),
        searching: Cell::new(false),
        toast_turn: Cell::new(0),
        toast_timer: Timer::default(),
        toast_action: RefCell::default(),
        queue_list: RefCell::new(None),
        cleared: RefCell::default(),
        queue_items: Rc::new(VecModel::default()),
        lyrics: RefCell::default(),
        lyric_lines: Rc::new(VecModel::default()),
        panel_timer: Timer::default(),
        queue_seen: Cell::default(),
        demo_position: 31.,
        home_turn: Cell::new(0),
        home_page: Default::default(),
        more: RefCell::new(None),
        loading_more: Cell::new(false),
        jacket: RefCell::new(None),
        art_for: RefCell::default(),
        art_turn: Cell::new(0),
        seeking: Cell::new(None),
        set: RefCell::new(set),
        set_groups: Rc::new(VecModel::default()),
        around: RefCell::default(),
        cookie_header: RefCell::default(),
        signing_in: Cell::new(false),
        save_timer: Timer::default(),
        note_timer: Timer::default(),
        viz_look: RefCell::default(),
        back_look: Cell::new((false, false, 100, 100)),
        loud: Cell::new(0.85),
        like_edits: Cell::new(0),
        art_track: RefCell::default(),
        ab: Cell::default(),
        sleep: Cell::default(),
        sleep_timer: Timer::default(),
        notice_timer: Timer::default(),
        outside: RefCell::default(),
        phone: RefCell::default(),
        lounge: RefCell::default(),
        lounge_picks: Rc::new(VecModel::default()),
        tell_timer: Timer::default(),
        states_timer: Timer::default(),
        splash: Timer::default(),
        hidden: Cell::new(false),
        login_window: RefCell::default(),
        window_turn: Cell::new(0),
        lists: RefCell::default(),
        login_turn: Cell::new(0),
        form_turn: Cell::new(0),
        side_lists: Rc::new(VecModel::default()),
        picks: Rc::new(VecModel::default()),
        picks_on: Rc::new(VecModel::default()),
        drop_timer: Timer::default(),
        card: RefCell::new(None),
        stats: RefCell::default(),
        stat_tracks: Rc::new(VecModel::default()),
        stat_artists: Rc::new(VecModel::default()),
        listen: RefCell::default(),
        skipper: RefCell::new(SponsorBlockClient::new()),
        announced: RefCell::default(),
        skips: Cell::new(0),
        over: Cell::new(false),
        moved: Cell::new(false),
        wanted: Cell::new(None),
        tries: Cell::new(0),
        trouble_turn: Cell::new(0),
        network: Timer::default(),
        art_missing: Cell::new(false),
        art_again: Cell::new(false),
        error_seen: Cell::new(false),
        anim: RefCell::new(Anim {
            accent_from: start,
            accent_to: start,
            accent_now: start,
            accent_at: None,
            fade_at: None,
            art_at: None,
            last: Instant::now(),
            last_bands: Instant::now(),
            eq_step: 0,
            hue: 0,
        }),
        viz: RefCell::new(viz::Viz::new()),
        stage: Rc::default(),
        viz_on: Cell::new(false),
        fixed_viz: flag("--demo-viz"),
        frames: Timer::default(),
        poll: Timer::default(),
        resize: Timer::default(),
        clock: Timer::default(),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    let s = app.s();
    s.set_greeting(greeting().into());
    s.set_stars(ModelRc::new(VecModel::from(stars())));
    s.set_quick(ModelRc::from(
        app.quick.clone() as Rc<dyn Model<Data = Item>>
    ));
    s.set_sections(ModelRc::from(
        app.sections.clone() as Rc<dyn Model<Data = Section>>
    ));
    s.set_page_sections(ModelRc::from(
        app.page.clone() as Rc<dyn Model<Data = Section>>
    ));
    s.set_duo(ModelRc::from(app.duo.clone() as Rc<dyn Model<Data = Duo>>));
    s.set_backs(ModelRc::from(
        app.backs.clone() as Rc<dyn Model<Data = Item>>
    ));
    s.set_suggests(ModelRc::from(
        app.suggests.clone() as Rc<dyn Model<Data = Suggest>>
    ));
    s.set_queue(ModelRc::from(
        app.queue_items.clone() as Rc<dyn Model<Data = Item>>
    ));
    s.set_passed(ModelRc::from(
        app.passed_items.clone() as Rc<dyn Model<Data = Item>>
    ));
    s.set_lyrics(ModelRc::from(
        app.lyric_lines.clone() as Rc<dyn Model<Data = LyricLine>>
    ));
    s.set_set_groups(ModelRc::from(
        app.set_groups.clone() as Rc<dyn Model<Data = SetGroup>>
    ));
    s.set_stat_tracks(ModelRc::from(
        app.stat_tracks.clone() as Rc<dyn Model<Data = StatRank>>
    ));
    s.set_stat_artists(ModelRc::from(
        app.stat_artists.clone() as Rc<dyn Model<Data = StatRank>>
    ));
    s.set_lists(ModelRc::from(
        app.side_lists.clone() as Rc<dyn Model<Data = Item>>
    ));
    s.set_lounge_picks(ModelRc::from(
        app.lounge_picks.clone() as Rc<dyn Model<Data = bool>>
    ));
    s.set_picks_on(ModelRc::from(
        app.picks_on.clone() as Rc<dyn Model<Data = bool>>
    ));
    s.set_picks(ModelRc::from(
        app.picks.clone() as Rc<dyn Model<Data = Item>>
    ));
    app.back.restore_login();
    app.sync_login();
    app.apply_settings();
    if app.set.borrow().panel_pinned {
        app.open_panel("queue");
    }
    app.connect();
    if let Some(e) = &app.back.engine {
        let volume = app.set.borrow().volume.clamp(0., 1.);
        e.set_volume(volume);
        s.set_volume(volume);
        if volume > 0.001 {
            app.loud.set(volume);
        }
    }
    app.rebuild_backdrop(false);

    if let Some(dir) = demo.clone() {
        show_demo(&app, &dir);
        if let Some(page) = value("--demo-page") {
            demo_page(&app, &dir, &page);
        }
    } else {
        app.start_phone(&dir);
        app.load_lounge(&dir);
        #[cfg(feature = "probe")]
        probe::start(&app);
        app.show_last_home();
        app.fetch_home();
        app.refresh_lists();
        let device = app.set.borrow().audio_output_device.clone();
        if let (Some(e), false) = (&app.back.engine, device.is_empty()) {
            // Without it the system's own stays.
            let _ = e.set_output_device(Some(device));
        }
        if value("--play").is_none() {
            app.restore_playback();
        }
        if app.set.borrow().start_view == "player" {
            let me = app.clone();
            Timer::single_shot(Duration::from_millis(300), move || {
                me.s().invoke_show_player()
            });
        }
    }
    if let Some(id) = value("--play") {
        // For measurements: starts a song without a click.
        let w: Vec<&str> = id.split('|').collect();
        let id = w[0];
        let art = match w.get(3) {
            Some(url) if url.starts_with("http") => url.to_string(),
            name => format!(
                "https://i.ytimg.com/vi/{id}/{}.jpg",
                name.unwrap_or(&"hqdefault")
            ),
        };
        app.start(js_item_to_track(&json!({ "id": id, "title": w.get(1).unwrap_or(&id), "artistName": w.get(2).unwrap_or(&""), "thumbnail": art })), None, None);
    }
    if let Some(q) = value("--search") {
        app.start_search(&q);
    }
    if let Some((kind, id)) = value("--open").and_then(|v| {
        v.split_once(':')
            .map(|(k, i)| (k.to_string(), i.to_string()))
    }) {
        app.open_value(&json!({ "kind": kind, "id": id }));
    }
    if flag("--player") {
        let me = app.clone();
        Timer::single_shot(Duration::from_millis(300), move || {
            me.s().invoke_show_player()
        });
    }
    if let Some(script) = value("--script") {
        drive::run(&app, &script);
    }
    if let Some(by) = value("--scroll").and_then(|v| v.parse::<f32>().ok()) {
        let me = app.clone();
        Timer::single_shot(Duration::from_millis(1800), move || {
            me.ui.invoke_test_scroll(by)
        });
    }
    if demo.is_none() {
        app.check_updates_later();
    }
    app.start_splash();
    app.show_moon();
    app.ui.show().expect("window");
    #[cfg(windows)]
    if app.back.engine.is_some() {
        Timer::single_shot(Duration::from_millis(500), || on_ui(|a| a.start_smtc()));
    }
    // Goes on without a window, which may be put away in the tray.
    slint::run_event_loop_until_quit().expect("event loop");

    app.leave_phone();
    app.leave_lounge();
    app.finish_drop_at_end();
    app.finish_listening();
    app.keep_playback();
    app.save_settings();
    if let Some(e) = &app.back.engine {
        e.stop();
    }
    APP.with(|a| a.borrow_mut().take());
    rt.shutdown_timeout(Duration::from_millis(300));
}

/// What YouTube Music plays after a song, for the account if there is one.
async fn up_next(
    client: Option<llm_ytm::cookies::AuthenticatedYtmClient>,
    id: &str,
    list: Option<&str>,
) -> Result<Vec<Track>, String> {
    // YouTube Music does not know the playlists of this computer, and is not told of them.
    let list = list.filter(|l| !llm_storage::is_local_list(l));
    if let Some(c) = client {
        if let Ok(t) = c.fetch_up_next(id, list).await {
            if !t.is_empty() {
                return Ok(t);
            }
        }
    }
    fetch_up_next_public(id, list).await
}

/// Puts up to 25 songs the queue does not have yet behind it. False when there were none.
fn line_up(queue: &mut Vec<Track>, more: Vec<Track>) -> bool {
    let mut known: std::collections::HashSet<String> = queue.iter().map(|t| t.id.clone()).collect();
    let before = queue.len();
    queue.extend(
        more.into_iter()
            .filter(|t| known.insert(t.id.clone()))
            .take(25),
    );
    queue.len() > before
}

/// Fixed contents, to compare pictures of the screens.
fn show_demo(app: &Rc<App>, dir: &str) {
    let songs = [
        ("moonlit", "月明かりのメモ"),
        ("harbor", "Harbor Lights — 港の灯り"),
        ("neon", "Neon Rain"),
        ("paper", "紙の月"),
        ("snow", "雪のあとの静けさ"),
    ];
    let title = |k: &str| songs.iter().find(|s| s.0 == k).map_or("", |s| s.1);
    let pic = |k: &str| format!("file:{dir}/{k}.jpg");
    let song = |k: &str, id: String, kind: &str| json!({ "kind": kind, "id": id, "title": title(k), "subtitle": "Lunar Demo • シングル • 1:35", "artistName": "Lunar Demo", "albumName": "試作のための五曲", "duration": "1:35", "durationSecs": 95, "thumbnail": pic(k) });
    let quick: Vec<Value> = songs
        .iter()
        .map(|s| song(s.0, format!("demo-{}", s.0), "song"))
        .collect();
    let rows = json!([
        song("paper", "demo-paperr".into(), "song"),
        song("snow", "demo-snowr".into(), "video"),
        song("neon", "demo-neonr".into(), "song")
    ]);
    let cards: Vec<Value> = songs.iter().map(|s| json!({ "kind": "album", "id": format!("A{}", s.0), "title": s.1, "subtitle": "アルバム • Lunar Demo", "thumbnail": pic(s.0) })).collect();
    app.show_home(&json!({ "quickPicks": quick, "sections": [{ "title": "おすすめの曲", "items": rows }, { "title": "おすすめのアルバム", "items": cards }] }));
    app.play(js_item_to_track(&quick[0]));
    let s = app.s();
    // Without settings the lyrics have this size.
    s.set_lyrics_size(16.5);
    s.set_volume(0.8);
    s.set_position(31. / 95.);
    s.set_cur_time("0:31".into());
    s.set_playing(app.fixed_viz);
    s.set_status(
        if app.fixed_viz {
            "再生中"
        } else {
            "一時停止中"
        }
        .into(),
    );
}

/// The further screens with the same made-up contents as in tools/ref.mjs.
fn demo_page(app: &Rc<App>, dir: &str, page: &str) {
    let songs = [
        ("moonlit", "月明かりのメモ"),
        ("harbor", "Harbor Lights — 港の灯り"),
        ("neon", "Neon Rain"),
        ("paper", "紙の月"),
        ("snow", "雪のあとの静けさ"),
    ];
    let pic = |k: &str| format!("file:{dir}/{k}.jpg");
    let cards = |kind: &str, mark: &str, sub: &str| {
        songs.iter().map(|s| json!({ "kind": kind, "id": format!("{mark}{}", s.0), "title": s.1, "subtitle": sub, "thumbnail": pic(s.0) })).collect::<Vec<_>>()
    };
    let many: Vec<Value> = (0..14)
        .map(|i| {
            let (k, title) = songs[i % 5];
            let n = if i > 0 { i.to_string() } else { String::new() };
            json!({ "kind": "song", "id": format!("demo-{k}{n}"), "title": title, "subtitle": "Lunar Demo • 試作のための五曲", "artistName": "Lunar Demo", "albumName": "試作のための五曲", "duration": "1:35", "durationSecs": 95, "thumbnail": pic(k) })
        })
        .collect();
    let mut placed = many.clone();
    for (i, v) in placed.iter_mut().enumerate() {
        v["setVideoId"] = format!("place{i}").into();
        v["artistId"] = "Udemo".into();
    }
    let bare: Vec<Value> = many
        .iter()
        .map(|v| {
            let mut v = v.clone();
            v["thumbnail"] = "".into();
            v
        })
        .collect();
    let videos: Vec<Value> = many[5..8]
        .iter()
        .map(|v| {
            let mut v = v.clone();
            v["kind"] = "video".into();
            v
        })
        .collect();
    let albums = cards("album", "A", "アルバム • Lunar Demo");
    let artists = cards("artist", "U", "アーティスト");
    let of = |kind: &str, title: &str, sub: &str, desc: &str, sections: Value| json!({ "kind": kind, "title": title, "subtitle": sub, "description": desc, "thumbnail": if kind == "library" { String::new() } else { pic("harbor") }, "playAll": if kind == "library" { Value::Null } else { many[0].clone() }, "sections": sections });
    let name = "試作のための五曲";
    let found = json!({ "songs": many[..5], "videos": videos, "albums": albums, "artists": artists[..3], "playlists": cards("playlist", "P", "Lunar Demo • 5曲") });
    let nav = |kind: &str| pages::Nav::Page {
        kind: kind.into(),
        id: "demo".into(),
        title: String::new(),
        thumbnail: String::new(),
    };
    let answer = match page {
        "search" | "songs" => Some((
            found,
            pages::Nav::Search {
                query: "月".into(),
                filter: if page == "songs" { "song" } else { "all" }.into(),
            },
        )),
        "album" => Some((
            of(
                page,
                name,
                "Lunar Demo • 2026",
                "",
                json!([{ "title": "収録曲", "items": bare }]),
            ),
            nav(page),
        )),
        "playlist" | "picker" | "manage" => Some((
            of(
                "playlist",
                name,
                "ゆめ • 14曲 • 22:10",
                "夜に聴くためのプレイリストです。",
                json!([{ "title": "収録曲", "items": placed }]),
            ),
            pages::Nav::Page {
                kind: "playlist".into(),
                id: "Pmoonlit".into(),
                title: String::new(),
                thumbnail: String::new(),
            },
        )),
        "artist" => Some((
            of(
                page,
                "Lunar Demo",
                "静かな夜のための音楽をつくっています。",
                "",
                json!([{ "title": "人気の曲", "items": many[..5] }, { "title": "アルバム", "items": cards("album", "A", "アルバム • 2026") }]),
            ),
            nav(page),
        )),
        "library" => {
            let all: Vec<Value> = cards("playlist", "P", "プレイリスト • 5曲")
                .into_iter()
                .chain(albums)
                .chain(artists[..2].to_vec())
                .collect();
            Some((
                of(
                    page,
                    "ライブラリ",
                    "",
                    "",
                    json!([{ "title": "", "items": all }]),
                ),
                nav(page),
            ))
        }
        _ => None,
    };
    app.demo_lists(cards("playlist", "P", ""));
    if let Some((v, to)) = answer {
        app.keep(to.key(), &v);
        app.go(to);
        if !matches!(page, "picker" | "manage") {
            return;
        }
    }
    // The same with playlists that are only on this computer.
    if let (Some(page), Ok(l)) = (page.strip_prefix("here"), app.back.own_lists()) {
        let some = [&many[1..2], &many[3..4], &many[6..14]].concat();
        let _ = l.create("作業用", "", &many[2..9]);
        let id = l.create(
            "夜にひとりで聴く",
            "ログインしなくても使えるリストです。",
            &some,
        );
        let id = id.unwrap_or_default();
        app.demo_lists(cards("playlist", "P", ""));
        match page {
            "new" => {
                app.ask_new(false);
                app.s().set_form_name("朝の支度".into());
                app.set_form_place(true);
            }
            "pick" => app.ask_pick(vec![many[3].clone()]),
            "library" => app.go_name("library"),
            _ => app.go(pages::Nav::Page {
                kind: "playlist".into(),
                id,
                title: String::new(),
                thumbnail: String::new(),
            }),
        }
        return;
    }
    match page {
        "newpl" => app.ask_new(false),
        "mini" => app.s().set_mini(true),
        "more" => app.s().invoke_show_player(),
        "theater" => app.s().invoke_toggle_theater(),
        "picker" => app.demo_pick(),
        "manage" => app.ask_manage(),
        "suggest" => {
            app.s().set_query("月".into());
            app.show_suggest(
                ["月明かり", "月の歌", "月光"]
                    .iter()
                    .map(|t| pages::term(t, "⌕"))
                    .collect(),
                None,
                vec![many[0].clone(), artists[1].clone()],
            );
        }
        "queue" => {
            app.queue.borrow_mut().replace_with_tracks(
                many.iter().map(js_item_to_track).collect(),
                0,
                false,
            );
            app.open_panel(page);
        }
        "lyrics" => {
            let line = |i: usize| llm_core::LyricLine {
                time_secs: i as f64 * 4.,
                text: [
                    "ためしの歌詞です",
                    "一行ずつ光ります",
                    "This line is a sample",
                    "長い行はこのように折り返して二行になって表示されます",
                ][i % 4]
                    .into(),
            };
            app.set_lyrics(
                app.s().get_id().to_string(),
                llm_core::LyricsData {
                    synced: (0..24).map(line).collect(),
                    ..Default::default()
                },
            );
            app.open_panel(page);
        }
        "settings" => app.go_name(page),
        p if p.starts_with("lounge") => {
            {
                let mut q = app.queue.borrow_mut();
                q.items = many[..6].iter().map(js_item_to_track).collect();
                q.current_index = Some(0);
            }
            app.demo_lounge(p);
        }
        p if p.starts_with("phone") || p.starts_with("pair") => app.demo_phone(p),
        "keys" => {
            app.go_name("settings");
            app.show_keys();
        }
        "keyset" => {
            app.go_name("settings");
            app.change_key("", "open");
        }
        "stats" => {
            app.go_name(page);
            let artists = songs
                .iter()
                .enumerate()
                .map(|(i, (k, name))| llm_core::TopArtistStat {
                    artist_name: name.to_string(),
                    artist_id: None,
                    avatar_url: (i != 4).then(|| pic(k)),
                    plays: 40 - i as u64 * 7,
                    total_secs: 9000 - i as u64 * 1500,
                    track_count: 9 - i as u64,
                })
                .collect();
            let tracks = (0..10)
                .map(|i| (i, songs[i % 5]))
                .map(|(i, (k, name))| llm_core::TopTrackStat {
                    video_id: format!("demo-{k}{i}"),
                    title: name.into(),
                    artist: "Lunar Demo".into(),
                    thumbnail_url: Some(pic(k)),
                    plays: 20 - i as u64 * 2,
                    total_secs: 1900 - i as u64 * 170,
                })
                .collect();
            let hour = |i: usize| match i {
                22 => 7200,
                0..=6 => 0,
                i => i as u64 * 397 % 3100,
            };
            let st = ListeningStats {
                range: llm_core::StatsRange::Days30,
                total_plays: 143,
                total_secs: 33840,
                unique_tracks: 38,
                unique_artists: 9,
                streak_days: 6,
                peak_hour: Some(22),
                hourly_secs: std::array::from_fn(hour),
                weekday_secs: [5200, 3100, 4200, 2600, 6100, 7300, 6900],
                top_tracks: tracks,
                top_artists: artists,
            };
            // After the empty answer of the missing database.
            let me = app.clone();
            Timer::single_shot(Duration::from_millis(300), move || {
                me.render_stats(st.clone())
            });
        }
        other => eprintln!("--demo-page: unknown page {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_songs_are_lined_up() {
        let songs = |ids: &[&str]| -> Vec<Track> {
            let one = |id: &&str| js_item_to_track(&json!({ "id": id, "title": id }));
            ids.iter().map(one).collect()
        };
        let mut q = songs(&["a", "b"]);
        assert!(line_up(&mut q, songs(&["b", "c", "c", "d"])));
        assert_eq!(q.iter().map(|t| t.id.as_str()).collect::<String>(), "abcd");
        assert!(!line_up(&mut q, songs(&["a", "d"])));
    }
}
