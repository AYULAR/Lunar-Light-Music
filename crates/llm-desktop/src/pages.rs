//! Search, the pages of albums, playlists, artists, library and history, the way
//! back and forward between them, and the menu of a song or card.
use std::rc::Rc;
use std::time::{Duration, Instant};

use llm_core::{is_valid_video_id, SearchFilter, SearchGroups, SearchResultItem, Track};
use llm_storage::is_local_list;
use llm_ytm::cookies::{bare_playlist_id, fetch_up_next_public, HISTORY_PAGES};
use serde_json::{json, Value};
use slint::{Image, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::art::{self, Shape};
use crate::duo;
use crate::{
    fmt_secs, is_song, js_item_to_track, on_ui, text, track_to_js_item, App, Back, Item, ModelKey,
    Part, Section, Suggest,
};

const CACHE: Duration = Duration::from_secs(300);
const CACHED_PAGES: usize = 24;
/// Pages that are shown as they were while they are asked for anew.
const SHOWN_OLD: [&str; 5] = ["library", "history", "playlist", "album", "artist"];
/// How long the pointer rests on a card before its page is asked for.
const DWELL: Duration = Duration::from_millis(150);
const AHEAD_AT_ONCE: usize = 2;
const RECENT_SEARCHES: usize = 8;
const GROUPS: [(&str, &str); 5] = [
    ("songs", "曲"),
    ("videos", "ビデオ"),
    ("albums", "アルバム"),
    ("artists", "アーティスト"),
    ("playlists", "プレイリスト"),
];

/// What clicking a toast notification does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ToastAction {
    #[default]
    Dismiss,
    Player,
    Settings(&'static str),
    RestartUpdate,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Nav {
    Home,
    Search {
        query: String,
        filter: String,
    },
    Page {
        kind: String,
        id: String,
        title: String,
        thumbnail: String,
    },
}

impl Nav {
    /// A page of the sidebar.
    fn own(kind: &str, title: &str) -> Self {
        Nav::Page {
            kind: kind.into(),
            id: String::new(),
            title: title.into(),
            thumbnail: String::new(),
        }
    }

    /// The original of a song and others who sing it.
    pub fn compare(song: &Value) -> Self {
        let t = js_item_to_track(song);
        let of = json!({ "id": t.id, "title": t.title, "artistName": t.artists_display(), "durationSecs": t.duration_secs, "thumbnail": text(song, "thumbnail") });
        Nav::Page {
            kind: COMPARE.into(),
            id: of.to_string(),
            title: text(song, "title").into(),
            thumbnail: String::new(),
        }
    }

    pub fn key(&self) -> String {
        match self {
            Nav::Home => String::new(),
            Nav::Search { query, filter } => format!("search:{filter}:{query}"),
            Nav::Page { kind, id, .. } => format!("{kind}:{id}"),
        }
    }
}

pub struct Pages {
    pub now: Nav,
    back: Vec<(Nav, f32)>,
    forward: Vec<(Nav, f32)>,
    /// Counts openings, so that a late answer for another page is dropped.
    turn: u64,
    cache: Vec<(String, Instant, Value)>,
    /// Counts what was thrown out of `cache`: an answer from before that is not kept.
    dropped: u64,
    /// The card under the pointer, as a page's key.
    rests: String,
    /// Pages on their way before they were opened.
    ahead: Vec<String>,
    /// The list to play once its page is here, mixed or not, and what `radio` was then.
    wanted: Option<(String, bool, u64)>,
    /// What is on screen.
    pub shown: Value,
    last_query: String,
}

impl Pages {
    pub fn turn(&self) -> u64 {
        self.turn
    }

    /// The picture of the page on screen.
    pub fn shown_picture(&self) -> String {
        text(&self.shown, "thumbnail").into()
    }

    /// Pages whose key starts like this are asked for again.
    pub fn drop_cached(&mut self, start: &str) {
        self.dropped += 1;
        self.cache.retain(|c| !c.0.starts_with(start));
    }

    /// After signing in or out the pages may say something else.
    pub fn forget(&mut self) {
        self.dropped += 1;
        self.cache.clear();
    }
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            now: Nav::Home,
            back: vec![],
            forward: vec![],
            turn: 0,
            cache: vec![],
            dropped: 0,
            rests: String::new(),
            ahead: vec![],
            wanted: None,
            shown: Value::Null,
            last_query: String::new(),
        }
    }
}

#[derive(Clone)]
pub enum Act {
    Compare,
    Play,
    PlayList(bool),
    Radio,
    Next,
    Enqueue,
    Front,
    Remove,
    AddTo,
    /// Passes an artist over, or no longer.
    Pass(String),
    /// Chooses the song, or takes it out of the chosen ones.
    Choose,
    /// Something for all chosen songs.
    Chosen(&'static str),
    ChooseNone,
    Download,
    DropFrom,
    DropPlayed,
    Save,
    Open(String, String),
    Link(String),
}

fn album(a: &llm_core::AlbumSummary) -> Value {
    let artist = a.artists.join(", ");
    let year = a.year.map(|y| y.to_string()).unwrap_or_default();
    json!({ "id": a.id, "title": a.name, "subtitle": joined(&[&a.album_type, &artist, &year]), "kind": "album", "thumbnail": a.cover_url, "artistId": a.artist_id, "artistName": artist })
}

fn artist(a: &llm_core::ArtistSummary) -> Value {
    let sub = a
        .subscriber_count
        .map_or("アーティスト".into(), |n| format!("登録者 {n}"));
    json!({ "id": a.id, "title": a.name, "subtitle": sub, "kind": "artist", "thumbnail": a.avatar_url })
}

fn playlist(p: &llm_core::PlaylistSummary) -> Value {
    let count = p.track_count.map(|n| format!("{n}曲")).unwrap_or_default();
    json!({ "id": p.id, "title": p.name, "subtitle": joined(&[p.author.as_deref().unwrap_or(""), &count]), "kind": "playlist", "thumbnail": p.thumbnail_url })
}

fn joined(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" • ")
}

pub fn groups(g: &SearchGroups) -> Value {
    let video = |t| {
        let mut v = track_to_js_item(t);
        v["kind"] = "video".into();
        v
    };
    json!({
        "songs": g.songs.iter().map(track_to_js_item).collect::<Vec<_>>(),
        "videos": g.videos.iter().map(video).collect::<Vec<_>>(),
        "albums": g.albums.iter().map(album).collect::<Vec<_>>(),
        "artists": g.artists.iter().map(artist).collect::<Vec<_>>(),
        "playlists": g.playlists.iter().map(playlist).collect::<Vec<_>>(),
    })
}

/// Without the breaks: only the lines of one paragraph are cut where the room ends.
pub fn one_paragraph(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn in_playlist(tracks: &[Track], id: &str) -> Vec<Value> {
    let with = |t| {
        let mut v = track_to_js_item(t);
        v["playlistId"] = id.into();
        v
    };
    tracks.iter().map(with).collect()
}

/// The kind of the page [`Nav::compare`] opens.
const COMPARE: &str = "compare";

/// Songs from pages such as the home page do not say how long they are, and without
/// that no other recording could be told to be of the same song.
async fn with_length(mut t: Track) -> Result<Track, String> {
    if t.duration_secs.unwrap_or(0) == 0 {
        let mut near = Vec::new();
        if is_valid_video_id(&t.id) {
            near = fetch_up_next_public(&t.id, None).await?;
        }
        let same = near.into_iter().find(|n| n.id == t.id);
        t.duration_secs = same.and_then(|n| n.duration_secs).filter(|d| *d > 0);
    }
    if t.duration_secs.is_none() {
        return Err("曲の長さを確かめられませんでした".into());
    }
    Ok(t)
}

/// What is only here comes first, and is there without a login or a network, too.
async fn library(back: &Back) -> Result<Value, String> {
    let mut items = back.local_cards();
    let mut head = "";
    let name = match back.client() {
        Some(client) => match client.fetch_library_landing().await {
            Ok((theirs, name)) => {
                items.extend(theirs);
                name.unwrap_or("認証済み".into())
            }
            Err(e) if items.is_empty() => return Err(e),
            Err(_) => {
                head = "この端末だけ（YouTube Musicは読み込めませんでした）";
                String::new()
            }
        },
        None if items.is_empty() => return Err("ログインが必要です".into()),
        None => String::new(),
    };
    Ok(
        json!({ "kind": "library", "title": "ライブラリ", "subtitle": name, "sections": [{ "title": head, "items": items }] }),
    )
}

async fn fetch(back: &Back, kind: &str, id: &str) -> Result<Value, String> {
    if kind == "library" {
        return library(back).await;
    }
    if kind == "playlist" && is_local_list(id) {
        return back.own_lists()?.page(id);
    }
    let ytm = back.ytm.as_ref().ok_or("ネットワークを使えません")?;
    match kind {
        "album" => {
            let a = ytm.fetch_album_detail(id).await?;
            let items = in_playlist(&a.tracks, id);
            let year = a.year.map(|y| y.to_string()).unwrap_or_default();
            Ok(
                json!({ "kind": kind, "title": a.name, "subtitle": joined(&[&a.artists.join(", "), &year]), "thumbnail": a.cover_url, "playAll": items.first(), "sections": [{ "title": "収録曲", "items": items }] }),
            )
        }
        COMPARE => {
            let of: Value = serde_json::from_str(id).map_err(|e| e.to_string())?;
            let of_track = with_length(js_item_to_track(&of)).await?;
            let found = ytm.same_song(&of_track).await?;
            let duo = duo::of_page(&of_track, &found);
            let list = |t: &[Track]| t.iter().map(track_to_js_item).collect::<Vec<_>>();
            let name = if found.name.is_empty() {
                text(&of, "title")
            } else {
                &found.name
            };
            Ok(
                json!({ "kind": kind, "title": name, "subtitle": "歌ってみたの聴き比べ", "duo": duo, "sections": [
                { "title": "原曲", "items": if duo.is_null() { list(found.original.as_slice()) } else { vec![] } },
                { "title": "ほかの歌ってみた", "items": list(&found.covers) },
            ] }),
            )
        }
        "history" => {
            let client = back.client().ok_or("ログインが必要です")?;
            let items: Vec<Value> = client
                .fetch_history_items(HISTORY_PAGES)
                .await?
                .iter()
                .map(|i| track_to_js_item(&i.track))
                .collect();
            Ok(
                json!({ "kind": kind, "title": "履歴", "subtitle": "", "sections": [{ "title": "最近再生した曲", "items": items }] }),
            )
        }
        "playlist" => {
            // The account also sees its private ones.
            if let Some(client) = back.client() {
                if let Ok(p) = client.fetch_playlist_page(id).await {
                    let (tracks, places): (Vec<_>, Vec<_>) = p
                        .tracks
                        .into_iter()
                        .map(|t| (t.track, t.set_video_id))
                        .unzip();
                    let mut items = in_playlist(&tracks, bare_playlist_id(id));
                    for (v, place) in items.iter_mut().zip(places) {
                        v["setVideoId"] = place.into();
                    }
                    return Ok(
                        json!({ "kind": kind, "title": p.title, "subtitle": p.subtitle, "description": p.description, "owned": p.owned, "thumbnail": p.thumbnail, "playAll": items.first(), "sections": [{ "title": "収録曲", "items": items }] }),
                    );
                }
            }
            let p = ytm.fetch_playlist_detail(id).await?;
            let items = in_playlist(&p.tracks, bare_playlist_id(id));
            let secs: u64 = p.tracks.iter().filter_map(|t| t.duration_secs).sum();
            let time = if secs > 0 {
                fmt_secs(secs as f64)
            } else {
                String::new()
            };
            let sub = joined(&[
                p.author.as_deref().unwrap_or(""),
                &format!("{}曲", items.len()),
                &time,
            ]);
            Ok(
                json!({ "kind": kind, "title": p.name, "subtitle": sub, "thumbnail": p.thumbnail_url, "playAll": items.first(), "sections": [{ "title": "収録曲", "items": items }] }),
            )
        }
        "artist" => {
            let a = match ytm.fetch_artist_once(id).await {
                Ok(a) => a,
                Err(_) => ytm.fetch_artist_detail(id).await?,
            };
            let songs: Vec<Value> = a.tracks.iter().map(track_to_js_item).collect();
            let sub = a
                .description
                .filter(|d| !d.is_empty())
                .or(a.subscriber_count.map(|n| format!("登録者 {n}")))
                .unwrap_or_default();
            Ok(
                json!({ "kind": kind, "title": a.name, "subtitle": sub, "thumbnail": a.header_image_url, "playAll": songs.first(), "sections": [
                { "title": "人気の曲", "items": songs },
                { "title": "アルバム", "items": a.albums.iter().map(album).collect::<Vec<_>>() },
                { "title": "プレイリスト", "items": a.playlists.iter().map(playlist).collect::<Vec<_>>() },
            ] }),
            )
        }
        _ => Err("このページは開けません".into()),
    }
}

/// A playlist can hold a song more than once; its place there tells them apart.
pub fn place_key(id: &str, place: &str) -> String {
    format!("{id} {place}")
}

/// Every song of a page that was read.
pub fn songs_of(page: &Value) -> Vec<Value> {
    page["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["items"].as_array().cloned().unwrap_or_default())
        .filter(is_song)
        .collect()
}

impl App {
    /// A list entry; `known` keeps what a click on it needs.
    pub fn make_item(v: &Value) -> Item {
        let (artist, album) = (text(v, "artistName"), text(v, "albumName"));
        let sub = match text(v, "subtitle") {
            "" => text(v, "kind"),
            s => s,
        };
        let mut parts: Vec<Part> = vec![];
        for (i, p) in sub
            .split(" • ")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .enumerate()
        {
            if i > 0 {
                parts.push(Part {
                    text: " • ".into(),
                    ..Default::default()
                });
            }
            let (kind, id) = match p {
                p if p == artist && !text(v, "artistId").is_empty() => {
                    ("artist", text(v, "artistId"))
                }
                p if p == album && !text(v, "albumId").is_empty() => ("album", text(v, "albumId")),
                _ => ("", ""),
            };
            parts.push(Part {
                text: p.into(),
                kind: kind.into(),
                id: id.into(),
            });
        }
        if parts.iter().all(|p| p.id.is_empty()) {
            parts.clear();
        }
        let kind = text(v, "kind");
        let badge = match kind {
            "artist" => "アーティスト",
            "album" => "アルバム",
            "playlist" => "プレイリスト",
            _ => "",
        };
        let thumb = !text(v, "thumbnail").is_empty();
        let letter = || {
            text(v, "title")
                .chars()
                .next()
                .map(String::from)
                .unwrap_or_default()
        };
        Item {
            id: text(v, "id").into(),
            place: text(v, "setVideoId").into(),
            here: kind == "playlist" && is_local_list(text(v, "id")),
            kind: kind.into(),
            title: text(v, "title").into(),
            sub: sub.into(),
            parts: ModelRc::new(VecModel::from(parts)),
            dur: if thumb || is_song(v) {
                text(v, "duration").to_string()
            } else {
                letter()
            }
            .into(),
            badge: badge.into(),
            thumb,
            asked: false,
            img: Image::default(),
            ready: false,
            chosen: false,
        }
    }

    pub fn page_item(&self, v: &Value) -> Item {
        let key = place_key(text(v, "id"), text(v, "setVideoId"));
        let chosen = is_song(v) && self.choice.borrow().has(&key);
        self.page_items.borrow_mut().insert(key, v.clone());
        Item {
            chosen,
            ..Self::make_item(v)
        }
    }

    /// What a list entry was made of.
    pub fn known(&self, item: &Item) -> Option<Value> {
        self.page_items
            .borrow()
            .get(&place_key(&item.id, &item.place))
            .or(self.items.borrow().get(item.id.as_str()))
            .cloned()
    }

    fn page_section(&self, title: &str, items: &[Value], split: bool, carousel: bool) -> Section {
        let (cards, rows): (Vec<&Value>, Vec<&Value>) =
            items.iter().partition(|v| split && !is_song(v));
        let thumbs = rows.iter().any(|v| !text(v, "thumbnail").is_empty());
        let model = |l: Vec<&Value>| {
            ModelRc::new(VecModel::from(
                l.into_iter().map(|v| self.page_item(v)).collect::<Vec<_>>(),
            ))
        };
        Section {
            title: title.into(),
            cards: model(cards),
            rows: model(rows),
            carousel,
            numbered: true,
            thumbs,
        }
    }

    // ---- going from page to page ----

    pub fn go(self: &Rc<Self>, to: Nav) {
        let from = self.pages.borrow().now.clone();
        if from != to {
            let at = self.scroll_now();
            let mut p = self.pages.borrow_mut();
            p.back.push((from, at));
            if p.back.len() > 50 {
                p.back.remove(0);
            }
            p.forward.clear();
        }
        self.show(to, 0.);
    }

    fn scroll_now(&self) -> f32 {
        if self.pages.borrow().now == Nav::Home {
            self.s().get_scroll_y()
        } else {
            self.s().get_page_scroll()
        }
    }

    pub fn go_back(self: &Rc<Self>) {
        if self.s().get_expanded() && !self.s().get_closing() {
            self.s().invoke_hide_player();
            return;
        }
        let at = self.scroll_now();
        let to = {
            let mut p = self.pages.borrow_mut();
            let Some(to) = p.back.pop() else { return };
            let now = p.now.clone();
            p.forward.push((now, at));
            to
        };
        self.show(to.0, to.1);
    }

    pub fn go_forward(self: &Rc<Self>) {
        let at = self.scroll_now();
        let to = {
            let mut p = self.pages.borrow_mut();
            let Some(to) = p.forward.pop() else { return };
            let now = p.now.clone();
            p.back.push((now, at));
            to
        };
        self.show(to.0, to.1);
    }

    pub fn go_name(self: &Rc<Self>, name: &str) {
        self.hide_suggest();
        match name {
            "home" => self.go(Nav::Home),
            "search" => {
                let query = self.pages.borrow().last_query.clone();
                if !query.is_empty() && !matches!(self.pages.borrow().now, Nav::Search { .. }) {
                    let filter = self.s().get_filter().to_string();
                    self.go(Nav::Search { query, filter });
                }
                self.ui.invoke_focus_search();
            }
            "library" => self.go(Nav::own("library", "ライブラリ")),
            "history" => self.go(Nav::own("history", "履歴")),
            "stats" => self.go(Nav::own("stats", "統計")),
            _ => self.go(Nav::own("settings", "設定")),
        }
    }

    /// Opens the page that is shown once more, asking for it anew.
    pub fn reload(self: &Rc<Self>) {
        let now = self.pages.borrow().now.clone();
        self.show(now, 0.);
    }

    fn show(self: &Rc<Self>, to: Nav, scroll: f32) {
        let s = self.s();
        if s.get_expanded() {
            s.invoke_hide_player();
        }
        s.set_menu_open(false);
        if self.pages.borrow().now != to {
            self.finish_drop();
            self.sift_reset();
            self.choose_none();
        }
        s.set_lifting(false);
        let turn = {
            let mut p = self.pages.borrow_mut();
            p.now = to.clone();
            p.turn += 1;
            s.set_can_back(!p.back.is_empty());
            s.set_can_forward(!p.forward.is_empty());
            p.turn
        };
        // Once the page before is gone and this one is there.
        let me = self.clone();
        Timer::single_shot(Duration::from_secs(6), move || {
            if me.pages.borrow().turn == turn {
                me.back.rt.spawn_blocking(crate::memory::give_back);
            }
        });
        self.show_duo(&Value::Null);
        s.set_empty_title("".into());
        s.set_empty_action("".into());
        s.set_page_status("".into());
        self.list_opened(&to);
        if to == Nav::Home {
            s.set_greeting(crate::greeting().into());
            s.set_view("home".into());
            s.set_nav("home".into());
            // Nothing of the page stays in memory behind the home page.
            self.page.set_vec(vec![]);
            self.page_items.borrow_mut().clear();
            s.set_page_art(Image::default());
            s.set_page_ready(false);
            return;
        }
        s.set_turn(s.get_turn() + 1);
        s.set_intro(true);
        let cached = {
            let old = matches!(&to, Nav::Page { kind, .. } if SHOWN_OLD.contains(&kind.as_str()));
            self.pages
                .borrow()
                .cache
                .iter()
                .find(|c| c.0 == to.key() && (old || c.1.elapsed() < CACHE))
                .map(|c| (c.2.clone(), c.1.elapsed() >= CACHE))
        };
        match &to {
            Nav::Search { query, filter } => {
                s.set_view("search".into());
                s.set_nav("search".into());
                s.set_search_title(format!("「{query}」の検索結果").into());
                s.set_filter(filter.as_str().into());
                s.set_search_status("".into());
                self.pages.borrow_mut().last_query = query.clone();
                if s.get_query() != query.as_str() {
                    s.set_query(query.as_str().into());
                }
            }
            Nav::Page {
                kind,
                title,
                thumbnail,
                ..
            } => {
                s.set_view("page".into());
                s.set_nav(
                    if matches!(kind.as_str(), "library" | "history" | "stats" | "settings") {
                        kind.as_str()
                    } else {
                        ""
                    }
                    .into(),
                );
                s.set_page_kind(kind.as_str().into());
                s.set_page_title(title.as_str().into());
                s.set_page_sub("".into());
                s.set_page_desc("".into());
                s.set_page_playable(false);
                s.set_chip("all".into());
                s.set_page_ready(false);
                // The list's small picture stands in until the page is there, except for artists.
                let preview = !thumbnail.is_empty() && kind != "artist";
                s.set_page_thumb(preview);
                if preview && cached.is_none() {
                    self.page_art(thumbnail.clone(), false, turn);
                }
            }
            Nav::Home => {}
        }
        if let Some((v, old)) = cached {
            self.render(v.clone(), scroll);
            if let (true, Nav::Page { kind, id, .. }) = (old, to) {
                self.renew(kind, id, turn, v);
            }
            return;
        }
        self.page.set_vec(vec![]);
        s.set_page_loading(true);
        self.ui.invoke_page_jump(0.);
        match to {
            Nav::Search { query, filter } => self.search(query, filter, turn, scroll),
            Nav::Page { kind, .. } if kind == "settings" => {
                self.show_settings();
                self.jump_soon(scroll);
            }
            Nav::Page { kind, .. } if kind == "stats" => self.show_stats(scroll),
            Nav::Page { kind, .. } if kind == "library" && self.back.client().is_none() && self.back.local_cards().is_empty() => self.need_login("YouTube Music にログインしていません", "ライブラリや個人用プレイリストを表示するには、設定の一番上からログインしてください。"),
            Nav::Page { kind, .. } if kind == "history" && self.back.client().is_none() => self.show_history(scroll),
            // It is on its way already, and is shown when it comes.
            Nav::Page { .. } if self.pages.borrow().ahead.contains(&to.key()) => {}
            Nav::Page { kind, id, .. } => self.open_page(kind, id, turn, scroll),
            Nav::Home => {}
        }
    }

    fn open_page(self: &Rc<Self>, kind: String, id: String, turn: u64, scroll: f32) {
        self.fetched(kind, id, move |app, got| {
            if app.pages.borrow().turn == turn {
                match got {
                    Ok(v) => app.render(v, scroll),
                    Err(e) => app.failed("ページを開けませんでした", &e),
                }
            }
        });
    }

    /// Asks for a page and keeps it, unless something about it was changed meanwhile.
    pub fn fetched(
        self: &Rc<Self>,
        kind: String,
        id: String,
        then: impl FnOnce(&Rc<Self>, Result<Value, String>) + Send + 'static,
    ) {
        let (back, dropped) = (self.back.clone(), self.pages.borrow().dropped);
        self.back.rt.spawn(async move {
            let got = fetch(&back, &kind, &id).await;
            on_ui(move |app| {
                if app.pages.borrow().dropped == dropped {
                    if let Ok(v) = &got {
                        app.keep(format!("{kind}:{id}"), v);
                    }
                }
                then(app, got);
            });
        });
    }

    /// The page is shown as it was; what has changed since takes its place, but not once the
    /// person has scrolled, opened a menu or changed something there.
    fn renew(self: &Rc<Self>, kind: String, id: String, turn: u64, was: Value) {
        let dropped = self.pages.borrow().dropped;
        self.fetched(kind, id, move |app, got| {
            let Ok(v) = got else { return };
            let s = app.s();
            let still = {
                let p = app.pages.borrow();
                p.turn == turn && p.dropped == dropped && p.shown == was
            };
            if still
                && v != was
                && s.get_page_scroll() < 24.
                && !s.get_menu_open()
                && !s.get_lifting()
                && !s.get_choosing()
            {
                s.set_intro(false);
                let chip = s.get_chip();
                let at = app.scroll_now();
                app.render(v, at);
                if chip != "all" {
                    app.set_chip(&chip);
                }
            }
        });
    }

    /// The pointer came to a card or left it. Where it stays, the page is asked for already.
    pub fn rest_on(self: &Rc<Self>, item: &Item, on: bool) {
        let Some(v) = self.known(item) else { return };
        let (kind, id) = (text(&v, "kind").to_string(), text(&v, "id").to_string());
        if id.is_empty() || !matches!(kind.as_str(), "playlist" | "album" | "artist") {
            return;
        }
        let key = format!("{kind}:{id}");
        let mut p = self.pages.borrow_mut();
        if !on {
            if p.rests == key {
                p.rests.clear();
            }
            return;
        }
        p.rests = key.clone();
        drop(p);
        let me = self.clone();
        Timer::single_shot(DWELL, move || {
            {
                let mut p = me.pages.borrow_mut();
                let there = p.cache.iter().any(|c| c.0 == key && c.1.elapsed() < CACHE);
                let coming = p.ahead.contains(&key) || p.ahead.len() >= AHEAD_AT_ONCE;
                if p.rests != key || p.now.key() == key || there || coming {
                    return;
                }
                p.ahead.push(key.clone());
            }
            me.fetched(kind.clone(), id.clone(), move |app, got| {
                let (turn, waits) = {
                    let mut p = app.pages.borrow_mut();
                    p.ahead.retain(|k| *k != key);
                    (p.turn, p.now.key() == key)
                };
                app.play_wanted(&key, &got);
                // Opened meanwhile.
                if waits && app.s().get_page_loading() {
                    match got {
                        Ok(v) => app.render(v, 0.),
                        Err(_) => app.open_page(kind, id, turn, 0.),
                    }
                }
            });
        });
    }

    pub fn keep(&self, key: String, v: &Value) {
        let mut p = self.pages.borrow_mut();
        p.cache.retain(|c| c.0 != key);
        if p.cache.len() >= CACHED_PAGES {
            p.cache.remove(0);
        }
        p.cache.push((key, Instant::now(), v.clone()));
    }

    fn need_login(&self, title: &str, body: &str) {
        let s = self.s();
        s.set_page_loading(false);
        s.set_page_status("ログインが必要です。設定の一番上からログインしてください。".into());
        s.set_empty_title(title.into());
        s.set_empty_text(body.into());
        s.set_empty_action("設定でログイン".into());
    }

    pub fn failed(&self, title: &str, why: &str) {
        let s = self.s();
        s.set_page_loading(false);
        s.set_empty_title(title.into());
        s.set_empty_text(why.into());
        s.set_empty_action("再試行".into());
        if s.get_view() == "page" {
            s.set_page_status(format!("読み込みに失敗しました: {why}").into());
        }
    }

    pub fn empty_clicked(self: &Rc<Self>) {
        if self.s().get_empty_action() == "再試行" {
            let now = self.pages.borrow().now.clone();
            self.show(now, 0.);
        } else {
            self.go_name("settings");
        }
    }

    /// Without a login only what was played here is known.
    fn show_history(self: &Rc<Self>, scroll: f32) {
        let played = self
            .back
            .db
            .as_ref()
            .and_then(|d| d.recent_tracks(100).ok())
            .unwrap_or_default();
        let items: Vec<Value> = played.iter().map(|p| track_to_js_item(&p.track)).collect();
        self.render(json!({ "kind": "history", "title": "履歴", "subtitle": "", "sections": [{ "title": "最近再生した曲", "items": items }] }), scroll);
    }

    fn shows_history(&self) -> bool {
        matches!(&self.pages.borrow().now, Nav::Page { kind, .. } if kind == "history")
    }

    /// Takes a song off the history: at once on the screen, then in the account, if there is
    /// one, and among the songs played last on this device.
    pub fn drop_played(self: &Rc<Self>, id: &str) {
        if !self.shows_history() {
            return;
        }
        self.take_off_history(id);
        let (back, id) = (self.back.clone(), id.to_string());
        self.back.rt.spawn(async move {
            let gone = match back.client() {
                Some(c) => matches!(c.delete_history_item(&id).await, Ok(true)),
                None => true,
            } && back.db.as_ref().is_none_or(|d| d.hide_played(&id).is_ok());
            on_ui(move |app| {
                // An answer from before the deletion may have been kept meanwhile.
                app.pages.borrow_mut().drop_cached("history:");
                let open = app.shows_history();
                if gone && open {
                    app.take_off_history(&id);
                } else if !gone {
                    app.toast("履歴から削除できませんでした", "", "");
                    if open {
                        app.reload();
                    }
                }
            });
        });
    }

    /// Only this row changes, so that the pointer is on the next one afterwards.
    fn take_off_history(self: &Rc<Self>, id: &str) {
        let mut p = self.pages.borrow_mut();
        p.drop_cached("history:");
        for sec in p.shown["sections"].as_array_mut().into_iter().flatten() {
            if let Some(items) = sec["items"].as_array_mut() {
                items.retain(|v| text(v, "id") != id);
            }
        }
        let left = p.shown.clone();
        drop(p);
        for sec in self.page.iter() {
            let Some(rows) = sec.rows.as_any().downcast_ref::<VecModel<Item>>() else {
                continue;
            };
            let Some(at) = rows.iter().position(|r| r.id == id) else {
                continue;
            };
            if rows.row_count() == 1 {
                // The page says that it is empty.
                return self.render(left, 0.);
            }
            // A picture on its way finds its row by its place, which is another one now.
            for i in at + 1..rows.row_count() {
                if let Some(mut r) = rows.row_data(i).filter(|r| r.asked && !r.ready) {
                    r.asked = false;
                    rows.set_row_data(i, r);
                }
            }
            rows.remove(at);
        }
    }

    /// Fills the page from the backend's answer, a search's or a page's.
    pub fn render(self: &Rc<Self>, v: Value, scroll: f32) {
        let s = self.s();
        s.set_page_loading(false);
        self.sweep_anew();
        s.set_lifting(false);
        self.page_items.borrow_mut().clear();
        let mut list = vec![];
        if s.get_view() == "search" {
            let mut total = 0;
            for (key, label) in GROUPS {
                let items = v[key].as_array().map_or(&[][..], |a| a);
                total += items.len();
                if !items.is_empty() {
                    let cards = matches!(key, "albums" | "playlists");
                    let mut sec = self.page_section(label, items, cards, cards);
                    sec.numbered = false;
                    list.push(sec);
                }
            }
            s.set_search_status(
                if total > 0 {
                    format!("{total}件")
                } else {
                    "結果が見つかりませんでした".into()
                }
                .into(),
            );
        } else {
            let kind = text(&v, "kind");
            s.set_page_title(text(&v, "title").into());
            s.set_page_sub(one_paragraph(text(&v, "subtitle")).into());
            s.set_page_desc(one_paragraph(text(&v, "description")).into());
            s.set_page_playable(v["playAll"]["id"].is_string());
            self.set_owned(v["owned"].as_bool());
            let thumb = text(&v, "thumbnail");
            s.set_page_thumb(!thumb.is_empty());
            if !thumb.is_empty() {
                self.page_art(thumb.into(), kind == "artist", self.pages.borrow().turn);
            }
            list = self.page_list(kind, &v["sections"]);
            if list.is_empty() && kind == "history" {
                s.set_empty_title("再生履歴がありません".into());
                s.set_empty_text("このアプリで再生した曲がここに並びます。".into());
            }
            self.show_duo(&v);
            if list.is_empty() && kind == COMPARE && self.duo.row_count() == 0 {
                s.set_empty_title("ほかの歌ってみたが見つかりませんでした".into());
                s.set_empty_text("同じ曲だと確かめられたものだけを、ここに並べます。".into());
            }
            if list.is_empty() && v["local"] == true {
                s.set_empty_title("まだ曲がありません".into());
                s.set_empty_text(
                    "曲を右クリックして「プレイリストに追加」を選ぶと、ここに並びます。".into(),
                );
            }
            if list.is_empty() && kind == "library" {
                s.set_empty_title("アイテムがありません".into());
                s.set_empty_text(
                    "このカテゴリにはまだ項目がありません。検索やホームから追加できます。".into(),
                );
            }
        }
        self.page.set_vec(list);
        self.pages.borrow_mut().shown = v;
        self.sync_sift();
        if self.sift.borrow().order > 0 || !s.get_sift_query().is_empty() {
            self.sift_page();
        }
        self.sweep_lists();
        self.sync_arrange();
        self.renew_choice();
        self.jump_soon(scroll);
    }

    fn page_list(&self, kind: &str, sections: &Value) -> Vec<Section> {
        let mut list = vec![];
        for sec in sections.as_array().into_iter().flatten() {
            let items = sec["items"].as_array().map_or(&[][..], |a| a);
            if !items.is_empty() {
                let mut sec = self.page_section(
                    text(sec, "title"),
                    items,
                    matches!(kind, "artist" | "library"),
                    kind == "artist",
                );
                sec.numbered = matches!(kind, "album" | "playlist");
                list.push(sec);
            }
        }
        list
    }

    /// Shows other songs of the playlist that is open, or the same ones in another order.
    pub fn fill_list(&self, sections: &Value) {
        let mut list = self.page_list("playlist", sections);
        if list.is_empty() {
            let title = text(&sections[0], "title");
            list.push(self.page_section(title, &[], false, false));
        }
        self.page.set_vec(list);
    }

    pub fn jump_soon(self: &Rc<Self>, scroll: f32) {
        let me = self.clone();
        let turn = self.pages.borrow().turn;
        // The list has its height only after it was laid out.
        Timer::single_shot(Duration::from_millis(1), move || {
            if me.pages.borrow().turn == turn {
                me.ui.invoke_page_jump(scroll);
            }
        });
        let me = self.clone();
        Timer::single_shot(Duration::from_millis(1100), move || {
            if me.pages.borrow().turn == turn {
                me.s().set_intro(false);
            }
        });
    }

    fn page_art(&self, url: String, wide: bool, turn: u64) {
        let (art, scale) = (self.back.art.patient(), self.scale());
        self.back.rt.spawn(async move {
            let mut urls = vec![url.clone()];
            if !wide {
                urls.insert(0, art::resized(&url, (146. * scale) as u32));
            }
            let Some(img) = art.picture(&urls).await else {
                return;
            };
            let _ = tokio::task::spawn_blocking(move || {
                let px = if wide {
                    let w = img.width().min(1600);
                    let img = image::imageops::resize(
                        &img,
                        w,
                        w * img.height() / img.width(),
                        image::imageops::FilterType::Triangle,
                    );
                    crate::backdrop::rounded(&img, img.width(), img.height(), 0.5)
                } else {
                    crate::backdrop::rounded(
                        &img,
                        (146. * scale) as u32,
                        (146. * scale) as u32,
                        15. * scale,
                    )
                };
                on_ui(move |app| {
                    if app.pages.borrow().turn == turn {
                        app.s().set_page_art(Image::from_rgba8(px));
                        app.s().set_page_ready(true);
                    }
                });
            })
            .await;
        });
    }

    pub fn set_chip(self: &Rc<Self>, kind: &str) {
        self.s().set_chip(kind.into());
        let shown = self.pages.borrow().shown.clone();
        let items: Vec<Value> = shown["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|s| s["items"].as_array().cloned().unwrap_or_default())
            .filter(|v| kind == "all" || text(v, "kind") == kind)
            .collect();
        let none = items.is_empty();
        self.page.set_vec(if none {
            vec![]
        } else {
            vec![self.page_section("", &items, true, false)]
        });
        self.s().set_empty_title(
            if none {
                "アイテムがありません"
            } else {
                ""
            }
            .into(),
        );
        self.s().set_empty_text(
            "このカテゴリにはまだ項目がありません。検索やホームから追加できます。".into(),
        );
        self.ui.invoke_page_jump(0.);
    }

    pub fn play_page(self: &Rc<Self>, shuffle: bool) {
        let shown = self.pages.borrow().shown.clone();
        let first = &shown["playAll"];
        if first["id"].as_str().is_none() {
            return;
        }
        let list = Some(text(first, "playlistId").to_string()).filter(|p| !p.is_empty());
        let songs = if list.is_some() {
            self.seen_songs()
        } else {
            vec![]
        };
        self.play_list(&songs, first, list, shuffle);
    }

    /// Plays the playlist or album of a card without opening it.
    pub fn play_card(self: &Rc<Self>, v: &Value, shuffle: bool) {
        let (kind, id) = (text(v, "kind").to_string(), text(v, "id").to_string());
        let key = format!("{kind}:{id}");
        // Whatever is played meanwhile counts on, and then this is not wanted any more.
        self.radio.set(self.radio.get() + 1);
        let (known, coming) = {
            let mut p = self.pages.borrow_mut();
            p.wanted = Some((key.clone(), shuffle, self.radio.get()));
            let known = p
                .cache
                .iter()
                .find(|c| c.0 == key && c.1.elapsed() < CACHE)
                .map(|c| c.2.clone());
            (known, p.ahead.contains(&key))
        };
        if let Some(v) = known {
            self.play_wanted(&key, &Ok(v));
        } else if !coming {
            self.fetched(kind, id, move |app, got| app.play_wanted(&key, &got));
        }
    }

    fn play_wanted(self: &Rc<Self>, key: &str, got: &Result<Value, String>) {
        let wanted = self.pages.borrow_mut().wanted.take_if(|w| w.0 == key);
        let Some((_, shuffle, _)) = wanted.filter(|w| w.2 == self.radio.get()) else {
            return;
        };
        let page = match got {
            Ok(v) => v,
            Err(e) => return self.toast("再生できませんでした", e, ""),
        };
        let songs = songs_of(page);
        let Some(first) = songs.first() else {
            return self.toast("再生できる曲がありません", text(page, "title"), "");
        };
        let list = Some(text(first, "playlistId").to_string()).filter(|p| !p.is_empty());
        self.play_list(&songs, first, list, shuffle);
    }

    fn play_list(
        self: &Rc<Self>,
        songs: &[Value],
        first: &Value,
        list: Option<String>,
        shuffle: bool,
    ) {
        let mut at = 0;
        if shuffle {
            if !songs.is_empty() {
                at = self.start.elapsed().subsec_nanos() as usize / 7 % songs.len();
            }
            // What the lounge plays is not thrown together for one list.
            if !self.in_lounge() {
                self.queue.borrow_mut().set_shuffle(true);
                self.s().set_shuffle(true);
            }
        }
        if songs.is_empty() {
            if self.sift.borrow().query.is_empty() {
                self.start(js_item_to_track(first), list, None);
            }
        } else {
            self.start_all(songs, at, list);
        }
    }

    // ---- search ----

    fn search(self: &Rc<Self>, query: String, filter: String, turn: u64, scroll: f32) {
        let kind = match filter.as_str() {
            "song" => SearchFilter::Tracks,
            "video" => SearchFilter::Videos,
            "album" => SearchFilter::Albums,
            "artist" => SearchFilter::Artists,
            "playlist" => SearchFilter::Playlists,
            _ => SearchFilter::All,
        };
        let key = Nav::Search {
            query: query.clone(),
            filter,
        }
        .key();
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let Some(ytm) = &back.ytm else {
                return on_ui(|app| app.failed("検索に失敗しました", "ネットワークを使えません"));
            };
            // The first page of each group is shown at once, the rest follows.
            let (mut found, more) = match ytm.search_first(&query, kind).await {
                Ok(r) => r,
                Err(e) => {
                    return on_ui(move |app| {
                        if app.pages.borrow().turn == turn {
                            app.failed("検索に失敗しました", &e)
                        }
                    })
                }
            };
            let v = groups(&found);
            let last = more.is_empty();
            let k = key.clone();
            on_ui(move |app| {
                if last {
                    app.keep(k, &v);
                }
                if app.pages.borrow().turn == turn {
                    app.render(v, scroll);
                }
            });
            if last {
                return;
            }
            let whole = ytm.search_more(&mut found, more).await;
            let v = groups(&found);
            on_ui(move |app| {
                if whole {
                    app.keep(key, &v);
                }
                if app.pages.borrow().turn == turn {
                    app.grow_search(v);
                }
            });
        });
    }

    /// Adds what the full result has beyond the first pages, below what is shown.
    fn grow_search(self: &Rc<Self>, v: Value) {
        let mut total = 0;
        for (key, label) in GROUPS {
            let items = v[key].as_array().map_or(&[][..], |a| a);
            total += items.len();
            let Some(sec) = self.page.iter().find(|s| s.title == label) else {
                continue;
            };
            let list = if matches!(key, "albums" | "playlists") {
                &sec.cards
            } else {
                &sec.rows
            };
            if let Some(m) = list.as_any().downcast_ref::<VecModel<Item>>() {
                // Not by their number: some may have been taken off again.
                let have: std::collections::HashSet<_> = m.iter().map(|i| i.id).collect();
                m.extend(
                    items
                        .iter()
                        .filter(|v| !have.contains(text(v, "id")))
                        .map(|v| self.page_item(v))
                        .collect::<Vec<_>>(),
                );
            }
        }
        self.s().set_search_status(format!("{total}件").into());
        self.pages.borrow_mut().shown = v;
        self.sweep_lists();
    }

    pub fn start_search(self: &Rc<Self>, query: &str) {
        let query = query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let mut recent = self.recent_searches();
        if self.set.borrow().record_search_history {
            recent.retain(|r| *r != query);
            recent.insert(0, query.clone());
            recent.truncate(RECENT_SEARCHES);
            self.save_searches(&recent);
        }
        self.s().set_query(query.as_str().into());
        self.hide_suggest();
        self.go(Nav::Search {
            query,
            filter: "all".into(),
        });
    }

    pub fn set_filter(self: &Rc<Self>, filter: &str) {
        let now = self.pages.borrow().now.clone();
        if let Nav::Search { query, .. } = now {
            self.show(
                Nav::Search {
                    query,
                    filter: filter.into(),
                },
                0.,
            );
        }
    }

    fn recent_searches(&self) -> Vec<String> {
        let read =
            |f: &std::path::PathBuf| serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok();
        self.back
            .searches_file
            .as_ref()
            .and_then(read)
            .unwrap_or_default()
    }

    pub fn clear_searches(&self) {
        self.save_searches(&[]);
    }

    fn save_searches(&self, list: &[String]) {
        if let Some(f) = &self.back.searches_file {
            let _ = std::fs::write(f, json!(list).to_string());
        }
    }

    // ---- suggestions ----

    pub fn query_focus(self: &Rc<Self>, on: bool) {
        self.searching.set(on);
        if on {
            self.suggest();
        } else {
            let me = self.clone();
            self.suggest_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(180),
                move || me.hide_suggest(),
            );
        }
    }

    pub fn query_edited(self: &Rc<Self>) {
        let me = self.clone();
        self.suggest_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(250),
            move || me.suggest(),
        );
    }

    pub fn hide_suggest(&self) {
        self.suggest_timer.stop();
        self.suggest_turn.set(self.suggest_turn.get() + 1);
        self.s().set_suggest_open(false);
        self.s().set_suggest_active(-1);
        self.suggests.set_vec(vec![]);
        self.suggest_items.borrow_mut().clear();
    }

    pub fn suggest(self: &Rc<Self>) {
        self.suggest_timer.stop();
        let turn = self.suggest_turn.get() + 1;
        self.suggest_turn.set(turn);
        let query = self.s().get_query().trim().to_string();
        if query.is_empty() {
            let recent = self.recent_searches();
            let played = self
                .back
                .db
                .as_ref()
                .filter(|_| self.set.borrow().show_recent_plays)
                .and_then(|d| d.recent_tracks(5).ok())
                .unwrap_or_default();
            let played: Vec<Value> = played.iter().map(|p| track_to_js_item(&p.track)).collect();
            let mut rows = vec![];
            if !recent.is_empty() {
                rows.push(Suggest {
                    label: "検索履歴".into(),
                    clear: true,
                    ..Default::default()
                });
                rows.extend(recent.iter().map(|r| term(r, "◷")));
            }
            self.show_suggest(
                rows,
                if played.is_empty() {
                    None
                } else {
                    Some("最近再生した曲")
                },
                played,
            );
            return;
        }
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let Some(ytm) = &back.ytm else { return };
            let (terms, rich) = ytm.search_suggestions(&query).await.unwrap_or_default();
            let rich: Vec<Value> = rich
                .iter()
                .map(|r| match r {
                    SearchResultItem::Track(t) => track_to_js_item(t),
                    SearchResultItem::Album(a) => album(a),
                    SearchResultItem::Artist(a) => artist(a),
                    SearchResultItem::Playlist(p) => playlist(p),
                })
                .collect();
            on_ui(move |app| {
                if app.suggest_turn.get() == turn && app.searching.get() {
                    app.show_suggest(terms.iter().map(|t| term(t, "⌕")).collect(), None, rich);
                }
            });
        });
    }

    pub fn show_suggest(&self, mut rows: Vec<Suggest>, label: Option<&str>, items: Vec<Value>) {
        if let Some(l) = label {
            rows.push(Suggest {
                label: l.into(),
                ..Default::default()
            });
        }
        let from = rows.len();
        rows.extend(items.iter().map(|v| Suggest {
            item: Self::make_item(v),
            ..Default::default()
        }));
        self.s().set_suggest_active(-1);
        self.s().set_suggest_open(!rows.is_empty());
        self.suggests.set_vec(rows);
        for (i, v) in items.iter().enumerate() {
            let radius = if text(v, "kind") == "artist" { 18. } else { 8. };
            self.load(
                text(v, "thumbnail"),
                Shape::Tile { side: 36., radius },
                ModelKey::Suggest,
                from + i,
                text(v, "id"),
            );
        }
        *self.suggest_items.borrow_mut() = items;
    }

    pub fn move_suggest(&self, by: i32) {
        let n = self.suggests.row_count() as i32;
        let pickable = |i: i32| {
            self.suggests
                .row_data(i as usize)
                .is_some_and(|r| !r.term.is_empty() || !r.item.id.is_empty())
        };
        let mut at = self.s().get_suggest_active();
        loop {
            at += by;
            if at < -1 {
                at = n - 1;
            }
            if at >= n {
                at = -1;
            }
            if at == -1 || pickable(at) {
                break;
            }
        }
        self.s().set_suggest_active(at);
    }

    pub fn submit(self: &Rc<Self>) {
        let at = self.s().get_suggest_active();
        if self.s().get_suggest_open() && at >= 0 {
            self.pick_suggest(at as usize);
        } else {
            let query = self.s().get_query();
            if self.found_invite(&query) {
                self.s().set_query("".into());
                return self.hide_suggest();
            }
            self.start_search(&query);
        }
    }

    pub fn pick_suggest(self: &Rc<Self>, i: usize) {
        let Some(row) = self.suggests.row_data(i) else {
            return;
        };
        if !row.term.is_empty() {
            self.start_search(&row.term);
            return;
        }
        let v = self
            .suggest_items
            .borrow()
            .iter()
            .find(|v| text(v, "id") == row.item.id.as_str())
            .cloned();
        self.hide_suggest();
        if let Some(v) = v {
            self.open_value(&v);
        }
    }

    pub fn drop_suggest(self: &Rc<Self>, i: usize) {
        let Some(row) = self.suggests.row_data(i) else {
            return;
        };
        let mut recent = self.recent_searches();
        recent.retain(|r| *r != row.term.as_str());
        self.save_searches(&recent);
        self.suggest();
    }

    pub fn clear_recent(self: &Rc<Self>) {
        self.save_searches(&[]);
        self.suggest();
    }

    // ---- opening things, and their menu ----

    pub fn open_value(self: &Rc<Self>, v: &Value) {
        if is_song(v) {
            if self.s().get_id() == text(v, "id") && !self.error_seen.get() {
                self.toggle();
                return;
            }
            let compares =
                matches!(&self.pages.borrow().now, Nav::Page { kind, .. } if kind == COMPARE);
            if compares {
                self.choose_backing(v);
            }
            if compares && !self.is_guest() && !self.queue.borrow().items.is_empty() {
                // From one singer to the next, and then on with the queue as it was.
                let i = self.queue.borrow_mut().play_next(js_item_to_track(v));
                self.queue_changed(Some(i));
                self.play_at(i);
                return;
            }
            let list = Some(text(v, "playlistId").to_string()).filter(|p| !p.is_empty());
            // Every song of the open list is known, however long it is.
            if list.is_some() && self.s().get_view() == "page" {
                let songs = self.seen_songs();
                let same = ["id", "playlistId", "setVideoId"];
                let at = songs.iter().position(|t| same.iter().all(|k| t[k] == v[k]));
                if let Some(at) = at {
                    self.start_all(&songs, at, list);
                    return;
                }
            }
            self.start(js_item_to_track(v), list, None);
            return;
        }
        self.go(Nav::Page {
            kind: text(v, "kind").into(),
            id: text(v, "id").into(),
            title: text(v, "title").into(),
            thumbnail: text(v, "thumbnail").into(),
        });
    }

    pub fn open_menu(&self, item: &Item, index: i32, x: f32, y: f32) {
        let v = if index >= 0 {
            self.queue
                .borrow()
                .items
                .get(index as usize)
                .map(track_to_js_item)
        } else {
            self.known(item)
        };
        let Some(v) = v else { return };
        let id = text(&v, "id").to_string();
        let kind = text(&v, "kind");
        let mut list: Vec<(&str, Act)> = vec![];
        // The two cards of a comparison (-2) are not in the list to choose from.
        if index == -1 && self.s().get_view() != "home" && is_song(&v) {
            if self.is_chosen(&v) {
                list.extend([
                    ("次に再生", Act::Chosen("next")),
                    ("キューに追加", Act::Chosen("queue")),
                    ("プレイリストに追加", Act::Chosen("list")),
                ]);
                if self.list_is_own() {
                    list.push(("プレイリストから削除", Act::Chosen("drop")));
                }
                list.extend([
                    ("この曲を選択から外す", Act::Choose),
                    ("選択をやめる", Act::ChooseNone),
                ]);
                return self.show_menu(v, index, list, x, y);
            }
            list.push(("選択", Act::Choose));
        }
        if is_song(&v) {
            list.extend([
                ("再生", Act::Play),
                ("ラジオを開始", Act::Radio),
                ("次に再生", Act::Next),
                ("キューに追加", Act::Enqueue),
                ("プレイリストに追加", Act::AddTo),
                ("歌ってみたを聴き比べる", Act::Compare),
            ]);
            if index >= 0 && index > self.s().get_queue_now() {
                list.extend([("先頭に移動", Act::Front), ("キューから削除", Act::Remove)]);
            }
            if index < 0 && self.list_is_own() {
                list.push(("プレイリストから削除", Act::DropFrom));
            }
            if index < 0 && self.shows_history() {
                list.push(("履歴から削除", Act::DropPlayed));
            }
            list.push(("ダウンロード", Act::Download));
        }
        if matches!(kind, "playlist" | "album") {
            list.extend([
                ("再生", Act::PlayList(false)),
                ("シャッフル再生", Act::PlayList(true)),
            ]);
        }
        let page = |kind: &str, id: &str| Act::Open(kind.into(), id.into());
        let artist = if kind == "artist" {
            &id
        } else {
            text(&v, "artistId")
        };
        if !artist.is_empty() {
            list.push(("アーティストへ移動", page("artist", artist)));
        }
        let singer = match kind {
            "artist" => text(&v, "title").to_string(),
            "song" | "video" => js_item_to_track(&v)
                .artists
                .first()
                .map(|a| a.split(", ").next().unwrap_or_default().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        if !singer.trim().is_empty() {
            let what = if self.is_passed(&singer) {
                "このアーティストを流す"
            } else {
                "このアーティストを流さない"
            };
            list.push((what, Act::Pass(singer)));
        }
        let album = if kind == "album" {
            &id
        } else {
            text(&v, "albumId")
        };
        if !album.is_empty() {
            list.push(("アルバムへ移動", page("album", album)));
        }
        if kind == "playlist" {
            list.push(("プレイリストを開く", page("playlist", &id)));
        }
        // Nobody else could open one that is only here.
        if is_local_list(&id) {
            return self.show_menu(v, index, list, x, y);
        }
        if kind == "playlist" {
            list.push((
                if self.lists.borrow().has(&id) {
                    "ライブラリから削除"
                } else {
                    "ライブラリに追加"
                },
                Act::Save,
            ));
        }
        let site = "https://music.youtube.com";
        list.push((
            "リンクをコピー",
            Act::Link(match kind {
                "playlist" => format!("{site}/playlist?list={}", bare_playlist_id(&id)),
                "album" => format!("{site}/browse/{id}"),
                "artist" => format!("{site}/channel/{id}"),
                _ => format!("{site}/watch?v={id}"),
            }),
        ));
        self.show_menu(v, index, list, x, y);
    }

    fn show_menu(&self, v: Value, index: i32, list: Vec<(&str, Act)>, x: f32, y: f32) {
        let s = self.s();
        s.set_menu(ModelRc::new(VecModel::from(
            list.iter()
                .map(|l| l.0.into())
                .collect::<Vec<slint::SharedString>>(),
        )));
        s.set_menu_x(x);
        s.set_menu_y(y);
        s.set_menu_open(true);
        *self.menu.borrow_mut() = (v, index, list.into_iter().map(|l| l.1).collect());
    }

    pub fn pick_menu(self: &Rc<Self>, i: usize) {
        self.s().set_menu_open(false);
        let (v, index, act) = {
            let m = self.menu.borrow();
            let Some(act) = m.2.get(i).cloned() else {
                return;
            };
            (m.0.clone(), m.1, act)
        };
        let (title, pic) = (text(&v, "title"), text(&v, "thumbnail"));
        let track = || js_item_to_track(&v);
        let at = usize::try_from(index).ok();
        match act {
            Act::Play => match at {
                Some(i) => self.play_at(i),
                None => {
                    let list = Some(text(&v, "playlistId").to_string()).filter(|p| !p.is_empty());
                    self.start(track(), list, None);
                }
            },
            Act::PlayList(shuffle) => self.play_card(&v, shuffle),
            Act::Radio => self.start(track(), Some(format!("RDAMVM{}", text(&v, "id"))), None),
            Act::Next => {
                if self.lounge_adds(vec![track()], true) {
                    return;
                }
                let i = self.queue.borrow_mut().play_next(track());
                self.queue_changed(Some(i));
                self.toast("次に再生に追加しました", title, pic);
            }
            Act::Enqueue => {
                if self.lounge_adds(vec![track()], false) {
                    return;
                }
                let i = self.queue.borrow_mut().enqueue_end(track());
                self.queue_changed(Some(i));
                self.toast("キューに追加しました", title, pic);
            }
            Act::Front if self.is_guest() => {
                let to = self.s().get_queue_now() + 1;
                self.queue_move(
                    at.unwrap_or(0),
                    if at < Some(to as usize) {
                        to as usize - 1
                    } else {
                        to as usize
                    },
                );
            }
            Act::Front => {
                let to = self.queue.borrow_mut().move_next(at.unwrap_or(0));
                self.queue_changed(to);
            }
            Act::Remove => self.queue_remove(at.unwrap_or(usize::MAX)),
            Act::Download => self.download_value(&v),
            Act::Compare => self.go(Nav::compare(&v)),
            Act::Pass(name) => self.pass_artist(&name, pic),
            Act::AddTo => self.ask_pick(vec![v.clone()]),
            Act::Choose => self.choose(Self::make_item(&v), false),
            Act::Chosen(what) => self.chosen_do(what),
            Act::ChooseNone => self.choose_none(),
            Act::DropFrom => self.drop_from_list(std::slice::from_ref(&v)),
            Act::DropPlayed => self.drop_played(text(&v, "id")),
            Act::Save => self.toggle_saved(text(&v, "id"), title, pic),
            Act::Open(kind, id) => {
                let same = text(&v, "id") == id;
                self.go(Nav::Page {
                    kind,
                    id,
                    title: if same { title.into() } else { String::new() },
                    thumbnail: if same { pic.into() } else { String::new() },
                });
            }
            Act::Link(url) => {
                self.ui.invoke_copy_text(url.as_str().into());
                self.toast("リンクをコピーしました", title, pic);
            }
        }
    }

    pub fn toast(self: &Rc<Self>, title: &str, sub: &str, pic: &str) {
        self.toast_with(title, sub, pic, ToastAction::Dismiss, 4500);
    }

    pub fn toast_with(
        self: &Rc<Self>,
        title: &str,
        sub: &str,
        pic: &str,
        action: ToastAction,
        ms: u64,
    ) {
        let s = self.s();
        *self.toast_action.borrow_mut() = action;
        s.set_toast_title(title.into());
        s.set_toast_sub(sub.into());
        s.set_toast_has_art(false);
        s.set_toast_art(Image::default());
        s.set_toast_undo(false);
        s.set_toast_open(true);
        let turn = self.toast_turn.get() + 1;
        self.toast_turn.set(turn);
        let me = self.clone();
        self.toast_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                // With a way back it stays until that is gone.
                if !me.s().get_toast_undo() {
                    me.s().set_toast_open(false);
                    *me.toast_action.borrow_mut() = ToastAction::Dismiss;
                }
            },
        );
        if pic.is_empty() {
            return;
        }
        let (art, url, scale) = (self.back.art.clone(), pic.to_string(), self.scale());
        self.back.rt.spawn(async move {
            let Some(px) = art
                .thumb(
                    url,
                    Shape::Tile {
                        side: 46.,
                        radius: 11.,
                    },
                    scale,
                )
                .await
            else {
                return;
            };
            on_ui(move |app| {
                if app.toast_turn.get() == turn {
                    app.s().set_toast_art(Image::from_rgba8(px));
                    app.s().set_toast_has_art(true);
                }
            });
        });
    }

    /// Opens the settings page and scrolls to the named group.
    pub fn open_settings_group(self: &Rc<Self>, group_title: &str) {
        self.go(Nav::own("settings", "設定"));
        let idx = (0..self.set_groups.row_count()).find(|&i| {
            self.set_groups
                .row_data(i)
                .is_some_and(|g| g.title == group_title)
        });
        let Some(idx) = idx else { return };
        self.s().set_settings_jump(-1);
        let me = self.clone();
        Timer::single_shot(Duration::from_millis(20), move || {
            if me.s().get_page_kind() == "settings" {
                me.s().set_settings_jump(idx as i32);
            }
        });
    }

    /// Closes what a press beside it closes.
    pub fn pressed_at(self: &Rc<Self>, x: f32, y: f32) {
        let s = self.s();
        let over = self.ui.invoke_over(x, y);
        if over == 2 {
            return;
        }
        s.set_menu_open(false);
        if over != 6 && over != 5 {
            s.set_more_open(false);
        }
        if over != 1 && self.searching.get() {
            self.ui.invoke_blur();
        }
        if !s.get_panel().is_empty() && !s.get_panel_pinned() && over != 3 && over != 4 && over != 6
        {
            self.close_panel();
        }
    }
}

pub fn term(t: &str, icon: &str) -> Suggest {
    Suggest {
        label: t.into(),
        term: t.into(),
        icon: icon.into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, secs: Value) -> Track {
        js_item_to_track(
            &json!({ "id": id, "title": "夜のしおり", "artistName": "作者A",
            "duration": "", "durationSecs": secs }),
        )
    }

    #[tokio::test]
    async fn a_song_of_unknown_length_is_not_said_to_have_no_covers() {
        let known = with_length(song("x", json!(200))).await.unwrap();
        assert_eq!(known.duration_secs, Some(200));
        assert!(with_length(song("x", Value::Null)).await.is_err());
    }

    /// The real home page and searches: `cargo test … -- --ignored --nocapture home_songs`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn home_songs_find_their_covers() {
        let ytm = llm_ytm::YtmClient::new().unwrap();
        let (shelves, _) = ytm.fetch_guest_home(None).await.unwrap();
        let items = shelves
            .iter()
            .filter_map(|s| s["items"].as_array())
            .flatten();
        let songs: Vec<Track> = items.filter(|v| is_song(v)).map(js_item_to_track).collect();
        let (mut before, mut after) = (0, 0);
        for t in songs.iter().take(12) {
            let old = ytm.same_song(t).await.unwrap().covers.len();
            let full = with_length(t.clone()).await.unwrap();
            let new = ytm.same_song(&full).await.unwrap().covers.len();
            println!("{} {:?}: {old} -> {new}", t.title, full.duration_secs);
            before += old;
            after += new;
        }
        assert!(after > before);
    }
}
