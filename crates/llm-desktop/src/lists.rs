//! The account's own playlists: their list in the sidebar, making, filling, renaming and
//! deleting them, and keeping others' playlists in the library.
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use llm_core::is_valid_video_id;
use llm_storage::{is_local_list, LocalLists, LOCAL_LABEL};
use llm_ytm::cookies::bare_playlist_id;
use serde_json::{json, Value};
use slint::{Model, TimerMode};

use crate::art::{self, Shape};
use crate::choose::named;
use crate::pages::{place_key, Nav};
use crate::{on_ui, text, App, Back, Item, ModelKey};

pub const PRIVACY: [(&str, &str); 3] = [
    ("PRIVATE", "非公開"),
    ("UNLISTED", "限定公開"),
    ("PUBLIC", "公開"),
];
const IN_SIDEBAR: usize = 16;
/// How long a list from the server is good enough to say what is in the library.
const FRESH: Duration = Duration::from_secs(180);
/// How long the server may lag behind a change made here.
const LAG: Duration = Duration::from_secs(60);
/// How long the songs of a list are good enough to search in: it may be changed on the
/// phone, too.
const INSIDE: Duration = Duration::from_secs(300);
/// How long a song taken out of a playlist can be put back.
const UNDO: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Lists {
    mine: Vec<Value>,
    ids: HashSet<String>,
    /// Made here, and not yet in the server's list.
    made: Vec<Value>,
    /// Put into the library (or taken out) here, and not yet so in the server's list.
    switched: HashMap<String, (bool, Instant)>,
    at: Option<Instant>,
    /// Whether the open page belongs to the account, when the page says so.
    owned: Option<bool>,
    side: Vec<Value>,
    /// The part of `side` that YouTube Music knows.
    library: Vec<Value>,
    /// The songs a playlist is being chosen or made for.
    songs: Vec<Value>,
    pub privacy: usize,
    /// Where the next new playlist goes, once that was chosen: only here, or not.
    here: Option<bool>,
    /// The playlists on offer for `songs`, and whether each has them all.
    offer: Vec<(Value, bool)>,
    /// The songs in the own playlists, as they were read a short while ago.
    insides: HashMap<String, (Instant, Arc<HashSet<String>>)>,
    /// Songs taken off the screen, but not yet out of their playlist.
    dropping: Option<Dropping>,
    /// New places that YouTube Music is told of one after another. The first is on its way.
    moves: VecDeque<Move>,
    /// What takes back the last one, as long as that is offered.
    moved: Option<Move>,
}

/// Puts one entry of a playlist before another one, or at the end.
#[derive(Clone)]
struct Move {
    list: String,
    place: String,
    before: Option<String>,
}

struct Dropping {
    list: String,
    songs: Vec<Value>,
    /// The page as it was, for the way back.
    page: Value,
}

/// The playlists of the library with whether they have the songs. Pictures come from `mine`,
/// what can be filled at all from the server.
fn offer(mine: &[Value], server: Vec<Value>) -> Vec<(Value, bool)> {
    if server.is_empty() {
        return mine.iter().map(|v| (v.clone(), false)).collect();
    }
    let pic = |id: &str| {
        let known = mine.iter().find(|m| bare(text(m, "id")) == bare(id));
        known.map(|m| m["thumbnail"].clone())
    };
    server
        .into_iter()
        .map(|mut v| {
            if let Some(p) = pic(text(&v, "id")).filter(|p| p.is_string()) {
                v["thumbnail"] = p;
            }
            let has = v["has"] == true;
            (v, has)
        })
        .collect()
}

fn bare(id: &str) -> String {
    bare_playlist_id(id).to_string()
}

/// The line under a playlist's name where songs are put into it.
fn pick_note(here: bool, has: bool) -> String {
    let parts = [(here, LOCAL_LABEL), (has, "追加済み")];
    let parts: Vec<&str> = parts.iter().filter(|p| p.0).map(|p| p.1).collect();
    parts.join(" • ")
}

impl Lists {
    pub fn has(&self, id: &str) -> bool {
        self.ids.contains(bare_playlist_id(id))
    }

    fn know(&mut self, server: Vec<Value>) {
        let there: HashSet<String> = server.iter().map(|v| bare(text(v, "id"))).collect();
        self.made
            .retain(|v| !there.contains(bare_playlist_id(text(v, "id"))));
        self.mine = server;
        self.mine.extend(self.made.iter().cloned());
        self.ids = self.mine.iter().map(|v| bare(text(v, "id"))).collect();
        let ids = &mut self.ids;
        self.switched.retain(|id, (saved, at)| {
            if at.elapsed() > LAG || *saved == ids.contains(id) {
                return false;
            }
            if *saved {
                ids.insert(id.clone());
            } else {
                ids.remove(id);
            }
            true
        });
        self.at = Some(Instant::now());
    }

    fn switch(&mut self, id: &str, saved: bool) {
        let id = bare(id);
        self.switched.insert(id.clone(), (saved, Instant::now()));
        if saved {
            self.ids.insert(id);
        } else {
            self.ids.remove(&id);
        }
    }

    /// What the sidebar shows, given the playlists of the library.
    fn sidebar(&self, mut library: Vec<Value>) -> Vec<Value> {
        let there: HashSet<String> = library.iter().map(|v| bare(text(v, "id"))).collect();
        library.extend(
            self.made
                .iter()
                .filter(|v| !there.contains(bare_playlist_id(text(v, "id"))))
                .cloned(),
        );
        library.truncate(IN_SIDEBAR);
        library
    }
}

enum Edit {
    New {
        title: String,
        about: String,
        /// None: only on this computer.
        privacy: Option<&'static str>,
        songs: Vec<Value>,
    },
    Add(Vec<Value>),
    /// The songs, and their places in the playlist when those are known.
    Drop(Vec<(String, String)>),
    Move(String, Option<String>),
    Keep(bool),
    Change {
        name: Option<String>,
        about: Option<String>,
    },
    Delete,
}

/// The songs' ids, each once.
fn ids(songs: &[Value]) -> Vec<String> {
    let mut seen = HashSet::new();
    let all = songs.iter().map(|v| text(v, "id").to_string());
    all.filter(|id| !id.is_empty() && seen.insert(id.clone()))
        .collect()
}

fn dropping(songs: &[Value]) -> Edit {
    let with_place = |v: &Value| (text(v, "id").into(), text(v, "setVideoId").into());
    Edit::Drop(songs.iter().map(with_place).collect())
}

impl Back {
    pub fn own_lists(&self) -> Result<&LocalLists, String> {
        let l = self.own_lists.as_ref();
        l.ok_or("この端末のプレイリストを開けませんでした".into())
    }

    /// The playlists that are only here, the one changed last first.
    pub fn local_cards(&self) -> Vec<Value> {
        let l = self.own_lists.as_ref().and_then(|l| l.all().ok());
        l.unwrap_or_default()
    }
}

/// The same changes to a playlist that is only here.
fn edit_here(l: &LocalLists, id: &str, what: Edit) -> Result<String, String> {
    match what {
        Edit::New {
            title,
            about,
            songs,
            ..
        } => return l.create(&title, &about, &songs),
        Edit::Add(songs) => l.add(id, &songs).map(|_| ())?,
        Edit::Drop(songs) => l.remove(id, &songs)?,
        Edit::Move(place, before) => l.arrange(id, &place, before.as_deref())?,
        Edit::Keep(_) => return Err("対象が不正です".into()),
        Edit::Change { name, about } => l.describe(id, name.as_deref(), about.as_deref())?,
        Edit::Delete => l.delete(id)?,
    }
    Ok(String::new())
}

/// Changes an own playlist, here or in the account; a new one's id comes back.
async fn edit(back: &Back, id: &str, what: Edit) -> Result<String, String> {
    if is_local_list(id) || matches!(what, Edit::New { privacy: None, .. }) {
        return edit_here(back.own_lists()?, id, what);
    }
    if back.auth.is_none() {
        // Fixed contents only: nothing leaves this machine.
        return Ok("PLdemo-new".into());
    }
    let c = back.client().ok_or("ログインが必要です")?;
    let sound = |v: Vec<String>| {
        if v.iter().all(|v| is_valid_video_id(v)) {
            Ok(v)
        } else {
            Err("対象が不正です".to_string())
        }
    };
    match what {
        Edit::New {
            title,
            about,
            privacy,
            songs,
        } => {
            let songs: Vec<String> = ids(&songs)
                .into_iter()
                .filter(|s| is_valid_video_id(s))
                .collect();
            return c
                .create_playlist(&title, &songs, privacy.unwrap_or("PRIVATE"), Some(&about))
                .await;
        }
        Edit::Add(v) => c.add_videos_to_playlist(id, &sound(ids(&v))?).await?,
        Edit::Drop(v) if v.iter().any(|(_, place)| place.is_empty()) => {
            let songs = v.into_iter().map(|(song, _)| song).collect();
            c.remove_videos_from_playlist(id, &sound(songs)?).await?
        }
        Edit::Drop(v) => {
            let places: Vec<_> = v.into_iter().map(|(song, place)| (place, song)).collect();
            c.remove_playlist_entries(id, &places).await?
        }
        Edit::Move(place, before) => c.move_playlist_entry(id, &place, before.as_deref()).await?,
        Edit::Keep(on) => c.set_playlist_library_saved(id, on).await?,
        Edit::Change { name, about } => {
            if let Some(n) = name {
                c.rename_playlist(id, &n).await?;
            }
            if let Some(a) = about {
                c.set_playlist_description(id, &a).await?;
            }
        }
        Edit::Delete => c.delete_playlist(id).await?,
    }
    Ok(String::new())
}

impl App {
    fn edit(
        self: &Rc<Self>,
        id: &str,
        what: Edit,
        then: impl FnOnce(&Rc<App>, Result<String, String>) + Send + 'static,
    ) {
        let (back, id) = (self.back.clone(), id.to_string());
        self.back.rt.spawn(async move {
            let done = edit(&back, &id, what).await;
            on_ui(move |app| then(app, done));
        });
    }

    pub fn open_list_id(&self) -> Option<String> {
        match &self.pages.borrow().now {
            Nav::Page { kind, id, .. } if kind == "playlist" => Some(id.clone()),
            _ => None,
        }
    }

    pub fn list_is_own(&self) -> bool {
        let l = self.lists.borrow();
        self.open_list_id()
            .is_some_and(|id| is_local_list(&id) || l.owned.unwrap_or_else(|| l.has(&id)))
    }

    /// Which buttons the head of a playlist has.
    fn sync_list_buttons(&self) {
        let id = self.open_list_id();
        let (saved, theirs) = {
            let l = self.lists.borrow();
            (
                id.as_ref().is_some_and(|id| l.has(id)),
                l.owned != Some(true) && !id.as_deref().is_some_and(is_local_list),
            )
        };
        let s = self.s();
        s.set_can_manage(self.list_is_own());
        s.set_can_save(id.is_some() && theirs);
        s.set_saved(saved);
        self.sync_arrange();
    }

    /// Another page is being opened.
    pub fn list_opened(self: &Rc<Self>, to: &Nav) {
        self.lists.borrow_mut().owned = None;
        self.sync_list_buttons();
        let old = self.lists.borrow().at.is_none_or(|at| at.elapsed() > FRESH);
        if old
            && self.back.client().is_some()
            && matches!(to, Nav::Page { kind, .. } if kind == "playlist")
        {
            self.fetch_mine(|_, _| {});
        }
    }

    pub fn set_owned(&self, owned: Option<bool>) {
        self.lists.borrow_mut().owned = owned;
        self.sync_list_buttons();
    }

    // ---- the lists ----

    fn fetch_mine(self: &Rc<Self>, then: impl FnOnce(&Rc<App>, Option<String>) + Send + 'static) {
        let back = self.back.clone();
        let turn = self.login_turn.get();
        self.back.rt.spawn(async move {
            let got = match back.client() {
                Some(c) => c.fetch_my_playlists().await,
                None => Err("ログインが必要です".into()),
            };
            on_ui(move |app| {
                if app.login_turn.get() != turn {
                    return;
                }
                let error = match got {
                    Ok(list) => {
                        app.lists.borrow_mut().know(list);
                        None
                    }
                    Err(e) => Some(e),
                };
                app.sync_list_buttons();
                then(app, error);
            });
        });
    }

    /// The playlists in the sidebar.
    pub fn refresh_lists(self: &Rc<Self>) {
        let Some(client) = self.back.client() else {
            self.show_side(vec![]);
            return;
        };
        self.show_side_again();
        let turn = self.login_turn.get();
        self.back.rt.spawn(async move {
            let Ok((items, _)) = client.fetch_library_landing().await else {
                return;
            };
            on_ui(move |app| {
                if app.login_turn.get() == turn {
                    let lists: Vec<Value> = items
                        .into_iter()
                        .filter(|v| text(v, "kind") == "playlist")
                        .collect();
                    app.show_side(lists);
                }
            });
        });
    }

    /// With what is only here as it is now.
    fn show_side_again(&self) {
        let library = std::mem::take(&mut self.lists.borrow_mut().library);
        self.show_side(library);
    }

    /// The playlists in the sidebar, in their order.
    pub fn side_ids(&self) -> Vec<String> {
        self.lists
            .borrow()
            .side
            .iter()
            .map(|v| text(v, "id").to_string())
            .collect()
    }

    pub fn show_side(&self, library: Vec<Value>) {
        let mut side = self.back.local_cards();
        side.extend(self.lists.borrow().sidebar(library.clone()));
        self.lists.borrow_mut().library = library;
        self.side_lists
            .set_vec(side.iter().map(Self::make_item).collect::<Vec<Item>>());
        self.list_art(&side, ModelKey::Side, 36.);
        self.lists.borrow_mut().side = side;
    }

    fn list_art(&self, list: &[Value], key: ModelKey, side: f32) {
        for (i, v) in list.iter().enumerate() {
            let url = art::resized(
                text(v, "thumbnail"),
                ((side * self.scale()) as u32).max(120),
            );
            self.load(
                &url,
                Shape::Tile { side, radius: 8. },
                key,
                i,
                text(v, "id"),
            );
        }
    }

    /// After a change: the sidebar, the library page and what is known of the own playlists.
    fn lists_changed(self: &Rc<Self>) {
        self.pages.borrow_mut().drop_cached("library:");
        if self.back.client().is_none() {
            return self.local_changed();
        }
        self.fetch_mine(|app, _| {
            app.refresh_lists();
            app.renew_library();
        });
    }

    /// The same when only a playlist of this computer was changed: nobody has to be asked.
    fn local_changed(self: &Rc<Self>) {
        self.pages.borrow_mut().drop_cached("library:");
        self.show_side_again();
        self.renew_library();
    }

    fn renew_library(self: &Rc<Self>) {
        if self.s().get_view() == "page" && self.s().get_page_kind() == "library" {
            self.reload();
        }
    }

    fn changed_in(self: &Rc<Self>, id: &str) {
        if is_local_list(id) {
            self.local_changed();
        } else {
            self.lists_changed();
        }
    }

    fn forget_list(&self, id: &str) {
        self.lists.borrow_mut().insides.remove(&bare(id));
        let mut p = self.pages.borrow_mut();
        for id in [id.to_string(), bare(id), format!("VL{}", bare(id))] {
            p.drop_cached(&format!("playlist:{id}"));
        }
    }

    pub fn open_list(self: &Rc<Self>, i: usize) {
        let v = self.lists.borrow().side.get(i).cloned();
        if let Some(v) = v {
            self.open_value(&v);
        }
    }

    // ---- the library ----

    pub fn toggle_saved(self: &Rc<Self>, id: &str, title: &str, pic: &str) {
        let saved = self.lists.borrow().has(id);
        let (key, title, pic) = (id.to_string(), title.to_string(), pic.to_string());
        self.edit(id, Edit::Keep(!saved), move |app, done| match done {
            Ok(_) => {
                app.lists.borrow_mut().switch(&key, !saved);
                app.sync_list_buttons();
                app.toast(
                    if saved {
                        "ライブラリから削除しました"
                    } else {
                        "ライブラリに追加しました"
                    },
                    &title,
                    &pic,
                );
                app.lists_changed();
            }
            Err(e) => app.toast(
                if saved {
                    "削除できませんでした"
                } else {
                    "追加できませんでした"
                },
                &e,
                &pic,
            ),
        });
    }

    pub fn save_shown(self: &Rc<Self>) {
        let Some(id) = self.open_list_id() else {
            return;
        };
        let title = self.s().get_page_title().to_string();
        let pic = self.pages.borrow().shown_picture();
        self.toggle_saved(&id, &title, &pic);
    }

    /// The songs leave the screen at once, and the playlist once the way back is gone.
    pub fn drop_from_list(self: &Rc<Self>, songs: &[Value]) {
        let Some(list) = self.open_list_id() else {
            return;
        };
        self.finish_drop();
        let page = self.pages.borrow().shown.clone();
        let mut left = page.clone();
        let key = |v: &Value| place_key(text(v, "id"), text(v, "setVideoId"));
        let gone: HashSet<String> = songs.iter().map(key).collect();
        for sec in left["sections"].as_array_mut().into_iter().flatten() {
            if let Some(items) = sec["items"].as_array_mut() {
                items.retain(|v| !gone.contains(&key(v)));
            }
        }
        let first = left["sections"][0]["items"][0].clone();
        left["playAll"] = first;
        self.render(left, self.s().get_page_scroll());
        self.lists.borrow_mut().dropping = Some(Dropping {
            list,
            songs: songs.to_vec(),
            page,
        });
        self.toast(
            "プレイリストから削除しました",
            &named(songs),
            songs.first().map_or("", |v| text(v, "thumbnail")),
        );
        self.offer_undo(vec![]);
    }

    /// The message that is shown gets a button to take back a removal: these songs of
    /// the queue, or without any the one from a playlist.
    pub fn offer_undo(self: &Rc<Self>, cleared: Vec<llm_core::Track>) {
        *self.cleared.borrow_mut() = cleared;
        self.lists.borrow_mut().moved = None;
        self.s().set_toast_undo(true);
        let me = self.clone();
        self.drop_timer.start(TimerMode::SingleShot, UNDO, move || {
            me.cleared.borrow_mut().clear();
            me.lists.borrow_mut().moved = None;
            me.finish_drop();
            if me.s().get_toast_undo() {
                me.s().set_toast_open(false);
            }
        });
    }

    /// Puts back what was taken off the screen last.
    pub fn undo_drop(self: &Rc<Self>) {
        self.drop_timer.stop();
        self.s().set_toast_open(false);
        if self.undo_clear() {
            return;
        }
        let moved = self.lists.borrow_mut().moved.take();
        if let Some(m) = moved {
            if self.open_list_id().as_ref() == Some(&m.list) {
                let from = self.place_at(&m.place);
                let behind = m.before.as_ref().map(|b| self.place_at(b));
                if let (Some(from), Some(songs)) = (from, self.song_count()) {
                    // Taking it out from before the other one moves that one up.
                    let to = match behind {
                        Some(Some(b)) if b > from => b - 1,
                        Some(Some(b)) => b,
                        _ => songs - 1,
                    };
                    self.shift_song(from, to);
                }
            }
            return self.tell_move(m);
        }
        let Some(d) = self.lists.borrow_mut().dropping.take() else {
            return;
        };
        if self.open_list_id().as_ref() == Some(&d.list) {
            self.render(d.page, self.s().get_page_scroll());
        }
    }

    fn song_count(&self) -> Option<usize> {
        let p = self.pages.borrow();
        p.shown["sections"][0]["items"].as_array().map(Vec::len)
    }

    /// A song of the open playlist was dragged to another place.
    pub fn move_song(self: &Rc<Self>, place: &str, from: usize, to: usize) {
        let there = self.song_count().is_some_and(|n| to < n) && self.place_at(place) == Some(from);
        let Some(list) = self
            .open_list_id()
            .filter(|_| there && from != to && self.s().get_can_arrange())
        else {
            return;
        };
        self.finish_drop();
        let back = Move {
            list: list.clone(),
            place: place.into(),
            before: self.place_behind(from),
        };
        self.shift_song(from, to);
        let song = self.pages.borrow().shown["sections"][0]["items"][to].clone();
        self.tell_move(Move {
            list,
            place: place.into(),
            before: self.place_behind(to),
        });
        self.toast(
            "曲順を変えました",
            text(&song, "title"),
            text(&song, "thumbnail"),
        );
        self.offer_undo(vec![]);
        self.lists.borrow_mut().moved = Some(back);
    }

    fn tell_move(self: &Rc<Self>, m: Move) {
        self.forget_list(&m.list);
        let first = {
            let mut l = self.lists.borrow_mut();
            l.moves.push_back(m);
            l.moves.len() == 1
        };
        if first {
            self.send_move();
        }
    }

    fn send_move(self: &Rc<Self>) {
        let Some(m) = self.lists.borrow().moves.front().cloned() else {
            return;
        };
        let what = Edit::Move(m.place, m.before);
        let list = m.list.clone();
        self.edit(&m.list, what, move |app, done| {
            app.lists.borrow_mut().moves.pop_front();
            app.forget_list(&list);
            if is_local_list(&list) {
                app.local_changed();
            }
            if let Err(e) = done {
                {
                    // The later ones counted on this one.
                    let mut l = app.lists.borrow_mut();
                    l.moves.retain(|m| m.list != list);
                    l.moved.take_if(|m| m.list == list);
                }
                app.toast("曲順を変えられませんでした", &e, "");
                app.list_filled(&list);
            }
            app.send_move();
        });
    }

    /// Takes the songs out of the playlist now.
    pub fn finish_drop(self: &Rc<Self>) {
        let Some(d) = self.lists.borrow_mut().dropping.take() else {
            return;
        };
        self.drop_timer.stop();
        if self.s().get_toast_undo() {
            self.s().set_toast_open(false);
        }
        self.forget_list(&d.list);
        let (id, songs) = (d.list.clone(), d.songs);
        self.edit(&d.list, dropping(&songs), move |app, done| {
            app.forget_list(&id);
            if is_local_list(&id) {
                app.local_changed();
            }
            if let Err(e) = done {
                app.toast("削除できませんでした", &e, text(&songs[0], "thumbnail"));
                app.list_filled(&id);
            }
        });
    }

    /// The program ends: what was taken off the screen still has to leave the playlist, and
    /// songs still have to get their new places.
    pub fn finish_drop_at_end(&self) {
        let (moves, dropped) = {
            let mut l = self.lists.borrow_mut();
            (std::mem::take(&mut l.moves), l.dropping.take())
        };
        if moves.is_empty() && dropped.is_none() {
            return;
        }
        let back = self.back.clone();
        let work = async move {
            for m in moves {
                edit(&back, &m.list, Edit::Move(m.place, m.before)).await?;
            }
            if let Some(d) = dropped {
                edit(&back, &d.list, dropping(&d.songs)).await?;
            }
            Ok::<_, String>(())
        };
        let done = self
            .back
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), work).await });
        if !matches!(done, Ok(Ok(_))) {
            eprintln!("playlist: the last change could not be made");
        }
    }

    /// The songs of a playlist have changed.
    fn list_filled(self: &Rc<Self>, id: &str) {
        self.forget_list(id);
        if self.s().get_view() == "page"
            && self
                .open_list_id()
                .is_some_and(|open| bare(&open) == bare(id))
        {
            self.reload();
        }
    }

    // ---- the windows ----

    fn say_form(&self, words: &str, bad: bool, busy: bool) {
        let s = self.s();
        s.set_form_note(words.into());
        s.set_form_bad(bad);
        s.set_form_busy(busy);
    }

    fn open_form(&self, name: &str, title: &str, about: &str) {
        let s = self.s();
        s.set_form_name(title.into());
        s.set_form_desc(about.into());
        s.set_form_armed(false);
        self.say_form("", false, false);
        self.form_turn.set(self.form_turn.get() + 1);
        self.open_modal(name);
    }

    pub fn set_privacy(&self, i: usize) {
        self.lists.borrow_mut().privacy = i;
        self.s().set_form_privacy(PRIVACY[i].1.into());
    }

    /// `with`: the songs a playlist was being chosen for go into the new one.
    pub fn ask_new(self: &Rc<Self>, with: bool) {
        if !with {
            self.lists.borrow_mut().songs.clear();
        }
        self.set_privacy(0);
        let signed_in = self.back.client().is_some() || self.back.auth.is_none();
        self.s().set_form_online(signed_in);
        let here = self.lists.borrow().here.unwrap_or(false);
        self.s().set_form_here(here || !signed_in);
        self.open_form("new", "", "");
    }

    /// Whether the new playlist is to be only on this computer. The next one starts with that.
    pub fn set_form_place(&self, here: bool) {
        if here || self.s().get_form_online() {
            self.lists.borrow_mut().here = Some(here);
            self.s().set_form_here(here);
        }
    }

    pub fn ask_manage(self: &Rc<Self>) {
        if self.list_is_own() {
            let s = self.s();
            let about = text(&self.pages.borrow().shown, "description").to_string();
            self.open_form("manage", &s.get_page_title(), &about);
        }
    }

    pub fn ask_pick(self: &Rc<Self>, songs: Vec<Value>) {
        self.finish_drop();
        let ids = ids(&songs);
        self.s().set_picks_for(songs.len() as i32);
        self.lists.borrow_mut().songs = songs;
        self.picks.set_vec(vec![]);
        self.picks_on.set_vec(vec![]);
        self.s().set_form_loading(true);
        self.open_form("pick", "", "");
        let turn = self.form_turn.get();
        if self.back.client().is_none() {
            return self.show_picks(vec![], None);
        }
        self.fetch_mine(move |app, error| {
            if app.form_turn.get() != turn {
                return;
            }
            let back = app.back.clone();
            app.back.rt.spawn(async move {
                let has = match back.client() {
                    Some(c) => c.fetch_playlists_for(&ids).await.unwrap_or_default(),
                    None => vec![],
                };
                on_ui(move |app| {
                    if app.form_turn.get() == turn {
                        app.show_picks(has, error);
                        app.look_inside(&ids);
                    }
                });
            });
        });
    }

    /// `server`: the playlists songs can be put into, as YouTube Music tells them; without
    /// them those of the library stand in.
    fn show_picks(&self, server: Vec<Value>, error: Option<String>) {
        let list = {
            let mut l = self.lists.borrow_mut();
            let having = self
                .back
                .own_lists()
                .and_then(|o| o.having(&ids(&l.songs)))
                .unwrap_or_default();
            let here = self.back.local_cards().into_iter().map(|mut v| {
                let has = having.contains(text(&v, "id"));
                v["has"] = has.into();
                (v, has)
            });
            l.offer = here.chain(offer(&l.mine, server)).collect();
            l.offer.iter().map(|o| o.0.clone()).collect::<Vec<_>>()
        };
        self.s().set_form_loading(false);
        match error {
            Some(e) => self.say_form(&format!("読み込みに失敗しました: {e}"), true, false),
            None => self.say_form("プレイリストがありません", false, false),
        }
        let has: Vec<bool> = self.lists.borrow().offer.iter().map(|o| o.1).collect();
        let items = list.iter().zip(&has).map(|(v, has)| Item {
            badge: pick_note(is_local_list(text(v, "id")), *has).into(),
            ..Self::make_item(v)
        });
        self.picks.set_vec(items.collect::<Vec<Item>>());
        self.picks_on.set_vec(has);
        self.s().set_picks_changed(false);
        self.list_art(&list, ModelKey::Picks, 44.);
    }

    /// YouTube Music may keep quiet about which playlists have the songs: then the playlists
    /// themselves are read, a few at a time.
    fn look_inside(&self, ids: &[String]) {
        let mut open = vec![];
        {
            let l = self.lists.borrow();
            for (v, _) in l.offer.iter().filter(|o| !o.0["has"].is_boolean()) {
                let id = text(v, "id").to_string();
                match l.insides.get(&bare(&id)) {
                    Some((at, songs)) if at.elapsed() < INSIDE => {
                        if ids.iter().all(|id| songs.contains(id)) {
                            open.push((id, true));
                        }
                    }
                    _ => open.push((id, false)),
                }
            }
        }
        let turn = self.form_turn.get();
        let few = Arc::new(tokio::sync::Semaphore::new(4));
        for (id, known) in open.into_iter().take(40) {
            if known {
                self.found_inside(&id);
                continue;
            }
            let Some(c) = self.back.client() else { return };
            let (few, ids) = (few.clone(), ids.to_vec());
            self.back.rt.spawn(async move {
                let Ok(_turn) = few.acquire().await else {
                    return;
                };
                let Ok(p) = c.fetch_playlist_page(&id).await else {
                    return;
                };
                let songs: HashSet<String> = p.tracks.into_iter().map(|t| t.track.id).collect();
                on_ui(move |app| {
                    let has = ids.iter().all(|id| songs.contains(id));
                    let kept = (Instant::now(), Arc::new(songs));
                    app.lists.borrow_mut().insides.insert(bare(&id), kept);
                    if has && app.form_turn.get() == turn {
                        app.found_inside(&id);
                    }
                });
            });
        }
    }

    /// The songs turn out to be in this playlist: it gets its tick, or needs no adding.
    fn found_inside(&self, id: &str) {
        let mut l = self.lists.borrow_mut();
        let Some(i) = l
            .offer
            .iter()
            .position(|o| bare(text(&o.0, "id")) == bare(id))
        else {
            return;
        };
        l.offer[i].1 = true;
        drop(l);
        self.picks_on.set_row_data(i, true);
        if let Some(mut item) = self.picks.row_data(i) {
            item.badge = pick_note(is_local_list(id), true).into();
            self.picks.set_row_data(i, item);
        }
        self.s().set_picks_changed(!self.picked().is_empty());
    }

    /// Ticks a playlist, or takes the tick away.
    pub fn pick_list(self: &Rc<Self>, i: usize) {
        let Some(on) = self.picks_on.row_data(i) else {
            return;
        };
        self.picks_on.set_row_data(i, !on);
        self.s().set_picks_changed(!self.picked().is_empty());
    }

    /// The playlists whose tick has changed, and whether the songs go into each.
    fn picked(&self) -> Vec<(Value, bool)> {
        let l = self.lists.borrow();
        l.offer
            .iter()
            .zip(self.picks_on.iter())
            .filter(|((_, has), on)| has != on)
            .map(|((v, _), on)| (v.clone(), on))
            .collect()
    }

    /// Puts the songs into the playlists that were ticked, and out of those no longer so.
    pub fn save_picks(self: &Rc<Self>) {
        let (changes, songs) = (self.picked(), self.lists.borrow().songs.clone());
        if changes.is_empty() {
            self.s().set_modal("".into());
            return;
        }
        self.s().set_form_busy(true);
        let (back, turn) = (self.back.clone(), self.form_turn.get());
        self.back.rt.spawn(async move {
            let mut into = vec![];
            let mut out = vec![];
            let mut why = None;
            let ids = ids(&songs);
            for (list, on) in changes {
                let what = if on {
                    Edit::Add(songs.clone())
                } else {
                    Edit::Drop(ids.iter().map(|id| (id.clone(), String::new())).collect())
                };
                match edit(&back, text(&list, "id"), what).await {
                    Ok(_) if on => into.push(list),
                    Ok(_) => out.push(list),
                    Err(e) => why = Some(format!("{}: {e}", text(&list, "title"))),
                }
            }
            on_ui(move |app| {
                let names = |l: &[Value]| {
                    let all: Vec<&str> = l.iter().map(|v| text(v, "title")).collect();
                    all.join("、")
                };
                let title = named(&songs);
                let pic = songs.first().map_or("", |v| text(v, "thumbnail"));
                app.close_form(turn);
                if why.is_none() {
                    app.choose_none();
                }
                match (&why, into.is_empty(), out.is_empty()) {
                    (Some(e), true, true) => app.toast("追加できませんでした", e, pic),
                    (Some(e), ..) => app.toast("一部を変更できませんでした", e, pic),
                    (_, _, true) => app.toast(
                        "プレイリストに追加しました",
                        &format!("{title} → {}", names(&into)),
                        pic,
                    ),
                    (_, true, _) => app.toast(
                        "プレイリストから削除しました",
                        &format!("{title} ← {}", names(&out)),
                        pic,
                    ),
                    _ => app.toast(
                        "プレイリストを変更しました",
                        &format!("追加: {}　削除: {}", names(&into), names(&out)),
                        pic,
                    ),
                }
                let mut here = false;
                for list in into.iter().chain(&out) {
                    app.list_filled(text(list, "id"));
                    here |= is_local_list(text(list, "id"));
                }
                if here {
                    app.local_changed();
                }
            });
        });
    }

    /// Closes the window an answer belongs to, not one opened since.
    fn close_form(&self, turn: u64) {
        if self.form_turn.get() == turn {
            self.s().set_modal("".into());
        }
    }

    pub fn form_go(self: &Rc<Self>) {
        let s = self.s();
        let (name, about) = (
            s.get_form_name().trim().to_string(),
            s.get_form_desc().trim().to_string(),
        );
        let turn = self.form_turn.get();
        if s.get_modal() == "new" {
            if name.is_empty() {
                return self.say_form("名前を入力してください", true, false);
            }
            self.say_form("作成中…", false, true);
            let (into, privacy) = {
                let l = self.lists.borrow();
                let online = (!s.get_form_here()).then_some(PRIVACY[l.privacy].0);
                (l.songs.clone(), online)
            };
            let songs = into.clone();
            self.edit(
                "",
                Edit::New {
                    title: name.clone(),
                    about,
                    privacy,
                    songs,
                },
                move |app, done| match done {
                    Ok(id) => {
                        if !is_local_list(&id) {
                            app.lists.borrow_mut().made.push(
                                json!({ "kind": "playlist", "id": id, "title": name, "thumbnail": "" }),
                            );
                        }
                        app.close_form(turn);
                        if !into.is_empty() {
                            app.choose_none();
                        }
                        app.toast(
                            "プレイリストを作成しました",
                            &name,
                            into.first().map_or("", |v| text(v, "thumbnail")),
                        );
                        app.changed_in(&id);
                    }
                    Err(e) if app.form_turn.get() == turn => {
                        app.say_form(&format!("作成できませんでした: {e}"), true, false)
                    }
                    Err(e) => app.toast("作成できませんでした", &e, ""),
                },
            );
            return;
        }
        let Some(id) = self.open_list_id() else {
            return;
        };
        let new_name =
            (!name.is_empty() && s.get_page_title() != name.as_str()).then(|| name.clone());
        let new_about = (text(&self.pages.borrow().shown, "description").trim() != about.trim())
            .then(|| about.clone());
        if new_name.is_none() && new_about.is_none() {
            return s.set_modal("".into());
        }
        self.say_form("", false, true);
        let key = id.clone();
        self.edit(
            &id,
            Edit::Change {
                name: new_name.clone(),
                about: new_about.clone(),
            },
            move |app, done| match done {
                Ok(_) => {
                    let title = new_name.unwrap_or_else(|| app.s().get_page_title().into());
                    for v in app
                        .lists
                        .borrow_mut()
                        .made
                        .iter_mut()
                        .filter(|v| bare(text(v, "id")) == bare(&key))
                    {
                        v["title"] = title.as_str().into();
                    }
                    if app.open_list_id().as_ref() == Some(&key) {
                        app.s().set_page_title(title.as_str().into());
                        if let Some(a) = new_about {
                            app.s()
                                .set_page_desc(crate::pages::one_paragraph(&a).into());
                            app.pages.borrow_mut().shown["description"] = a.into();
                        }
                    }
                    app.close_form(turn);
                    app.toast("保存しました", &title, "");
                    app.forget_list(&key);
                    app.changed_in(&key);
                }
                Err(e) if app.form_turn.get() == turn => {
                    app.say_form(&format!("保存できませんでした: {e}"), true, false)
                }
                Err(e) => app.toast("保存できませんでした", &e, ""),
            },
        );
    }

    /// The first press asks, the second deletes.
    pub fn form_delete(self: &Rc<Self>) {
        let s = self.s();
        if !s.get_form_armed() {
            s.set_form_armed(true);
            return;
        }
        let Some(id) = self.open_list_id() else {
            return;
        };
        s.set_form_busy(true);
        let (key, name, turn) = (
            id.clone(),
            s.get_page_title().to_string(),
            self.form_turn.get(),
        );
        self.edit(&id, Edit::Delete, move |app, done| match done {
            Ok(_) => {
                {
                    let mut l = app.lists.borrow_mut();
                    l.made.retain(|v| bare(text(v, "id")) != bare(&key));
                    l.library.retain(|v| bare(text(v, "id")) != bare(&key));
                }
                app.close_form(turn);
                app.toast("プレイリストを削除しました", &name, "");
                app.forget_list(&key);
                if app.open_list_id().as_ref() == Some(&key) {
                    app.go_back();
                }
                app.changed_in(&key);
            }
            Err(e) => {
                app.s().set_form_armed(false);
                if app.form_turn.get() == turn {
                    app.say_form(&format!("削除できませんでした: {e}"), true, false);
                } else {
                    app.toast("削除できませんでした", &e, "");
                }
            }
        });
    }

    /// Fixed contents for comparing the windows with the versions before 0.3.
    pub fn demo_lists(&self, lists: Vec<Value>) {
        self.lists.borrow_mut().know(lists.clone());
        self.show_side(lists);
        self.sync_list_buttons();
    }

    pub fn demo_pick(self: &Rc<Self>) {
        self.open_form("pick", "", "");
        let mut mine = self.lists.borrow().mine.clone();
        if let Some(v) = mine.get_mut(1) {
            v["has"] = true.into();
        }
        self.show_picks(mine, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(id: &str) -> Value {
        json!({ "kind": "playlist", "id": id, "title": id })
    }

    #[test]
    fn a_new_playlist_stays_until_the_server_lists_it() {
        let mut l = Lists {
            made: vec![list("PLnew")],
            ..Default::default()
        };
        l.know(vec![list("VLPLa")]);
        assert!(l.has("PLa") && l.has("VLPLnew") && l.mine.len() == 2);
        assert_eq!(l.sidebar(vec![list("VLPLa")]).len(), 2);
        l.know(vec![list("VLPLa"), list("VLPLnew")]);
        assert!(l.made.is_empty() && l.mine.len() == 2);
        assert_eq!(l.sidebar(vec![list("VLPLa"), list("PLnew")]).len(), 2);
    }

    #[test]
    fn the_offer_knows_which_lists_have_the_song() {
        let mut mine = list("VLPLa");
        mine["thumbnail"] = "a.jpg".into();
        let server = vec![
            json!({ "id": "PLa", "title": "a", "has": true, "thumbnail": "" }),
            json!({ "id": "PLb", "title": "b", "has": null }),
        ];
        let got = offer(std::slice::from_ref(&mine), server);
        assert!(got[0].1 && got[0].0["thumbnail"] == "a.jpg" && !got[1].1);
        assert_eq!(offer(std::slice::from_ref(&mine), vec![]), [(mine, false)]);
    }

    #[test]
    fn a_switch_holds_while_the_server_lags() {
        let mut l = Lists::default();
        l.know(vec![list("PLa")]);
        l.switch("VLPLa", false);
        l.switch("PLb", true);
        l.know(vec![list("PLa")]);
        assert!(!l.has("PLa") && l.has("PLb"));
        // Once the server says the same, its list alone counts.
        l.know(vec![list("PLb")]);
        assert!(l.switched.is_empty() && l.has("PLb"));
        l.know(vec![]);
        assert!(!l.has("PLb"));
    }

    #[test]
    fn the_sidebar_has_room_for_sixteen() {
        let l = Lists::default();
        assert_eq!(
            l.sidebar((0..30).map(|i| list(&format!("PL{i}"))).collect())
                .len(),
            IN_SIDEBAR
        );
    }
}

/// Tries what changes an account: a like is set and taken back, and a private playlist is
/// made, filled, renamed and deleted. Only the playlist made here is ever touched.
#[cfg(feature = "account-test")]
impl App {
    pub fn account_test(self: &Rc<Self>, liked: String, song: String) {
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let c = back.client().expect("a login");
            let wait = || tokio::time::sleep(Duration::from_secs(4));
            let loved = c.fetch_playlist_page("LM").await.map(|p| p.tracks.into_iter().map(|t| t.track.id).take(3).collect::<Vec<_>>()).unwrap_or_default();
            let mut states = vec![];
            for id in &loved {
                states.push(c.fetch_liked(id).await);
            }
            eprintln!("test: songs known to be liked {states:?}");
            let again = c.fetch_liked(&liked).await;
            eprintln!("test: the same song again {again:?}");
            let state = c.fetch_liked(&liked).await;
            eprintln!("test: liked at first {state:?}");
            if state == Ok(Some(false)) {
                // The heart of the player does the rest, as if this song were shown.
                let press = |id: String| on_ui(move |app| {
                    app.s().set_id(id.into());
                    app.toggle_like();
                });
                press(liked.clone());
                wait().await;
                eprintln!("test: after the heart {:?}", c.fetch_liked(&liked).await);
                press(liked.clone());
                wait().await;
                let end = c.fetch_liked(&liked).await;
                eprintln!("test: after the heart again {end:?}");
                if end != Ok(Some(false)) {
                    eprintln!("test: taken back directly {:?}", c.rate_track(&liked, false).await);
                }
            }
            if song == "-" {
                return;
            }
            let new = Edit::New { title: "Lunarテスト".into(), about: "動作確認用".into(), privacy: Some("PRIVATE"), songs: vec![] };
            let id = match edit(&back, "", new).await {
                Ok(id) if !id.is_empty() => id,
                other => return eprintln!("test: not made {other:?}"),
            };
            eprintln!("test: made {}", id.len());
            let look = |what: &'static str| {
                let (c, id) = (c.clone(), id.clone());
                async move {
                    wait().await;
                    let mine = c.fetch_my_playlists().await.map(|l| l.iter().any(|v| bare(text(v, "id")) == bare(&id)));
                    match c.fetch_playlist_page(&id).await {
                        Ok(p) => eprintln!("test: {what}: title {:?} about {:?} owned {:?} songs {} in my lists {mine:?}", p.title, p.description, p.owned, p.tracks.len()),
                        Err(e) => eprintln!("test: {what}: page {e}, in my lists {mine:?}"),
                    }
                }
            };
            look("made").await;
            eprintln!("test: add {:?}", edit(&back, &id, Edit::Add(vec![json!({ "id": song })])).await);
            look("filled").await;
            let change = Edit::Change { name: Some("Lunarテスト2".into()), about: Some("変更後".into()) };
            eprintln!("test: change {:?}", edit(&back, &id, change).await);
            look("changed").await;
            eprintln!("test: drop {:?}", edit(&back, &id, Edit::Drop(vec![(song, String::new())])).await);
            look("emptied").await;
            for _ in 0..3 {
                let gone = edit(&back, &id, Edit::Delete).await;
                eprintln!("test: delete {gone:?}");
                if gone.is_ok() {
                    break;
                }
                wait().await;
            }
            look("deleted").await;
            eprintln!("test: done");
        });
    }
}

/// `--script "list-test <song> <song>"`: makes one private playlist, fills and empties it the way
/// the windows do, and deletes it. No other playlist is changed.
#[cfg(feature = "account-test")]
impl App {
    pub fn list_test(self: &Rc<Self>, a: String, b: String) {
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let wait = |s| tokio::time::sleep(Duration::from_secs(s));
            let c = back.client().expect("a login");
            let new = Edit::New {
                title: "Lunarテスト".into(),
                about: "動作確認用".into(),
                privacy: Some("PRIVATE"),
                songs: vec![],
            };
            let id = match edit(&back, "", new).await {
                Ok(id) if id.len() > 10 => id,
                other => return eprintln!("test: not made {}", other.is_ok()),
            };
            eprintln!("test: made");
            wait(6).await;
            let look = |what: &'static str| {
                let (c, id, a, b) = (c.clone(), id.clone(), a.clone(), b.clone());
                async move {
                    let names = |t: &str| {
                        if t == a {
                            "A"
                        } else if t == b {
                            "B"
                        } else {
                            "?"
                        }
                    };
                    match c.fetch_playlist_page(&id).await {
                        Ok(p) => eprintln!(
                            "test: {what}: {:?}",
                            p.tracks
                                .iter()
                                .map(|t| (names(&t.track.id), t.set_video_id.is_some()))
                                .collect::<Vec<_>>()
                        ),
                        Err(e) => eprintln!("test: {what}: {e}"),
                    }
                    for song in [&a, &b] {
                        let l = c.fetch_playlists_for(std::slice::from_ref(song)).await;
                        let l = l.unwrap_or_default();
                        let this = l.iter().find(|v| bare(text(v, "id")) == bare(&id));
                        eprintln!(
                            "test:   {} in it: {:?} of {} lists",
                            names(song),
                            this.map(|v| v["has"].clone()),
                            l.len()
                        );
                    }
                }
            };
            look("empty").await;
            for song in [&a, &b] {
                let v = json!({ "kind": "song", "id": song, "title": "test" });
                on_ui(move |app| app.ask_pick(vec![v]));
                wait(6).await;
                let key = id.clone();
                on_ui(move |app| {
                    let l = app.lists.borrow();
                    let at = l
                        .offer
                        .iter()
                        .position(|o| bare(text(&o.0, "id")) == bare(&key));
                    drop(l);
                    eprintln!("test: offered {}", at.is_some());
                    if let Some(at) = at {
                        app.pick_list(at);
                        let only = app.picked();
                        if only.len() == 1 && bare(text(&only[0].0, "id")) == bare(&key) {
                            app.save_picks();
                        }
                    }
                });
                wait(7).await;
            }
            look("both added").await;
            let page = Nav::Page {
                kind: "playlist".into(),
                id: id.clone(),
                title: "test".into(),
                thumbnail: String::new(),
            };
            on_ui(move |app| app.go(page));
            wait(6).await;
            let take = |song: String, id: String| {
                on_ui(move |app| {
                    if app.open_list_id().map(|i| bare(&i)) != Some(bare(&id)) {
                        return eprintln!("test: another page is open");
                    }
                    let shown = app.pages.borrow().shown.clone();
                    let items = shown["sections"][0]["items"].as_array().cloned();
                    let v = items.unwrap_or_default();
                    match v.iter().find(|v| v["id"] == song.as_str()) {
                        Some(v) => app.drop_from_list(std::slice::from_ref(v)),
                        None => eprintln!("test: not on the page"),
                    }
                })
            };
            take(a.clone(), id.clone());
            wait(2).await;
            on_ui(|app| app.undo_drop());
            wait(8).await;
            look("taken out and put back").await;
            take(a.clone(), id.clone());
            wait(12).await;
            look("A taken out").await;
            for _ in 0..4 {
                let gone = edit(&back, &id, Edit::Delete).await;
                eprintln!("test: delete {gone:?}");
                if gone.is_ok() {
                    break;
                }
                wait(4).await;
            }
            wait(6).await;
            let mine = c.fetch_my_playlists().await;
            let left = mine.map(|l| l.iter().any(|v| bare(text(v, "id")) == bare(&id)));
            eprintln!("test: still in my lists {left:?}");
            eprintln!("test: done");
        });
    }
    /// `--script "ticks-test"`: whether the window marks the playlist a song is in. Only reads.
    pub fn ticks_test(self: &Rc<Self>) {
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let c = back.client().expect("a login");
            let l = c.fetch_playlists_for(&["0xSiBpUdW4E".into()]).await;
            for v in l.unwrap_or_default() {
                let id = text(&v, "id").to_string();
                let Ok(p) = c.fetch_playlist_page(&id).await else {
                    continue;
                };
                let Some(t) = p.tracks.last() else { continue };
                let song = json!({ "kind": "song", "id": t.track.id, "title": "test" });
                on_ui(move |app| app.ask_pick(vec![song]));
                tokio::time::sleep(Duration::from_secs(9)).await;
                let songs = p.tracks.len();
                on_ui(move |app| {
                    let l = app.lists.borrow();
                    let at = l
                        .offer
                        .iter()
                        .position(|o| bare(text(&o.0, "id")) == bare(&id));
                    let on = at.and_then(|i| app.picks_on.row_data(i));
                    let all = app.picks_on.iter().filter(|on| *on).count();
                    drop(l);
                    eprintln!(
                        "test: the last of {songs} songs: marked {on:?}, {all} marks, unsaved changes {}",
                        app.s().get_picks_changed()
                    );
                });
                return;
            }
        });
    }
}

/// `--script "order-test"`: makes one private playlist of five songs, drags one, takes that
/// back, takes two out and puts them in again the way the windows do, and deletes it. No other
/// playlist is changed.
#[cfg(feature = "account-test")]
impl App {
    pub fn order_test(self: &Rc<Self>) {
        const SONGS: [&str; 5] = [
            "dQw4w9WgXcQ",
            "0xSiBpUdW4E",
            "9bZkp7q19f0",
            "kJQP7kiw5Fk",
            "JGwWNGJdvx8",
        ];
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let wait = |s| tokio::time::sleep(Duration::from_secs(s));
            let c = back.client().expect("a login");
            let new = Edit::New {
                title: "Lunarテスト".into(),
                about: "動作確認用".into(),
                privacy: Some("PRIVATE"),
                songs: SONGS.iter().map(|s| json!({ "id": s })).collect(),
            };
            let id = match edit(&back, "", new).await {
                Ok(id) if id.len() > 10 => id,
                other => return eprintln!("test: not made {}", other.is_ok()),
            };
            eprintln!("test: made");
            wait(6).await;
            let look = |what: &'static str| {
                let (c, id) = (c.clone(), id.clone());
                async move {
                    let order: Option<Vec<_>> = c.fetch_playlist_page(&id).await.ok().map(|p| {
                        let at = |id: &str| SONGS.iter().position(|s| *s == id);
                        p.tracks.iter().map(|t| at(&t.track.id)).collect()
                    });
                    eprintln!("test: {what}: {order:?}");
                }
            };
            look("made, 0 1 2 3 4").await;
            let page = Nav::Page {
                kind: "playlist".into(),
                id: id.clone(),
                title: "test".into(),
                thumbnail: String::new(),
            };
            on_ui(move |app| app.go(page));
            wait(6).await;
            // Only ever on the page of the playlist made here.
            let on_page = |f: fn(&Rc<App>)| {
                let id = id.clone();
                on_ui(move |app| {
                    if app.open_list_id().map(|i| bare(&i)) == Some(bare(&id)) {
                        f(app);
                    } else {
                        eprintln!("test: another page is open");
                    }
                })
            };
            on_page(|app| {
                eprintln!("test: can be dragged {}", app.s().get_can_arrange());
                let place = app.place_behind(0).unwrap_or_default();
                app.move_song(&place, 1, 3);
            });
            wait(4).await;
            look("dragged down, 0 2 3 1 4").await;
            on_page(|app| app.undo_drop());
            wait(5).await;
            look("taken back, 0 1 2 3 4").await;
            on_page(|app| {
                let place = app.place_behind(0).unwrap_or_default();
                app.move_song(&place, 1, 4);
                let place = app.place_behind(2).unwrap_or_default();
                app.move_song(&place, 3, 0);
            });
            wait(6).await;
            look("two at once, 4 0 2 3 1").await;
            on_page(|app| {
                let rows = app.page.row_data(0).map(|s| s.rows);
                let row = |i| {
                    rows.as_ref()
                        .and_then(|r| r.row_data(i))
                        .unwrap_or_default()
                };
                app.choose(row(1), false);
                app.choose(row(2), true);
                eprintln!("test: chosen {}", app.s().get_chosen());
                app.chosen_do("drop");
            });
            wait(11).await;
            look("0 and 2 taken out, 4 3 1").await;
            let both = [0, 2].map(|i| json!({ "kind": "song", "id": SONGS[i], "title": "test" }));
            on_ui(move |app| app.ask_pick(both.to_vec()));
            wait(9).await;
            let key = id.clone();
            on_ui(move |app| {
                let l = app.lists.borrow();
                let same = |o: &(Value, bool)| bare(text(&o.0, "id")) == bare(&key);
                let at = l.offer.iter().position(same);
                drop(l);
                if let Some(at) = at {
                    app.pick_list(at);
                    let only = app.picked();
                    if only.len() == 1 && bare(text(&only[0].0, "id")) == bare(&key) {
                        return app.save_picks();
                    }
                }
                eprintln!("test: not offered");
            });
            wait(7).await;
            look("put in again, 4 3 1 0 2").await;
            for _ in 0..4 {
                let gone = edit(&back, &id, Edit::Delete).await;
                eprintln!("test: delete {gone:?}");
                if gone.is_ok() {
                    break;
                }
                wait(4).await;
            }
            wait(6).await;
            let mine = c.fetch_my_playlists().await;
            let left = mine.map(|l| l.iter().any(|v| bare(text(v, "id")) == bare(&id)));
            eprintln!("test: still in my lists {left:?}");
            eprintln!("test: done");
        });
    }
}
