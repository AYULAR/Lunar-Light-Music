//! Songs made with AI and artists someone does not want to hear. They are passed over where
//! songs come up by themselves; what was chosen by hand plays as ever. Whether a song was
//! made with AI is only what YouTube Music says of it, and nothing waits for that answer.
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use llm_core::{AiSongs, QueueState, Track};
use slint::{Model, ModelRc, VecModel};

use crate::pages::place_key;
use crate::{js_item_to_track, on_ui, track_to_js_item, App, Item, ModelKey};

/// So many songs ahead are looked at.
const AHEAD: usize = 6;
/// So many are asked for at once.
const AT_ONCE: usize = 4;

#[derive(Default)]
pub struct Pass {
    /// The songs of the queue nobody chose.
    pub auto: HashSet<String>,
    /// What YouTube Music said, as far as it was asked.
    known: HashMap<String, bool>,
    asking: HashSet<String>,
    /// Taken out of the queue, each with the song it stood behind.
    out: Vec<(Track, Option<String>)>,
    /// Not shown among the results of the open search.
    hidden: HashSet<String>,
    /// Someone wants to see those as well: now, or with the next drawing.
    reveal: bool,
    reveal_next: bool,
}

/// Whether the songs of this list come from YouTube Music and not from someone's choice:
/// what follows a single song, a radio or a mix. Its editors' playlists begin alike.
pub fn automatic(list: Option<&str>) -> bool {
    list.is_none_or(|l| {
        let l = l.strip_prefix("VL").unwrap_or(l);
        l.is_empty() || l.starts_with("RD") && !l.starts_with("RDCLAK")
    })
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Whether this artist is one of a song's. Several can stand in one name, as "A, B".
fn is_by(artists: &[String], name: &str) -> bool {
    let all = format!(", {}, ", artists.join(", ")).to_lowercase();
    all.contains(&format!(", {}, ", name.trim().to_lowercase()))
}

/// Puts a song back behind the one it followed, but never before what plays.
fn put_behind(q: &mut QueueState, track: Track, before: Option<&str>) -> usize {
    let now = q.current_index.map_or(0, |i| i + 1).min(q.items.len());
    let at = before
        .and_then(|id| q.items.iter().rposition(|t| t.id == id))
        .map_or(now, |i| (i + 1).max(now));
    q.items.insert(at, track);
    at
}

impl App {
    fn passes_over(&self, t: &Track) -> bool {
        let s = self.set.borrow();
        !s.kept_songs.contains(&t.id)
            && (s.ai_songs != AiSongs::Play && self.pass.borrow().known.get(&t.id) == Some(&true)
                || s.passed_artists.iter().any(|p| is_by(&t.artists, p)))
    }

    /// Another queue begins: nothing of the old one counts any more.
    pub fn pass_anew(&self) {
        let mut p = self.pass.borrow_mut();
        p.auto.clear();
        p.out.clear();
        drop(p);
        self.show_passed();
    }

    /// These songs came into the queue by themselves.
    pub fn came_alone<'a>(&self, ids: impl IntoIterator<Item = &'a String>) {
        self.pass.borrow_mut().auto.extend(ids.into_iter().cloned());
    }

    /// Someone put this song where it is.
    pub fn was_chosen(&self, id: &str) {
        self.pass.borrow_mut().auto.remove(id);
    }

    /// The ids among `tracks` that came into the queue by themselves.
    pub fn auto_in(&self, tracks: &[Track]) -> Vec<String> {
        let p = self.pass.borrow();
        let mut seen = HashSet::new();
        tracks
            .iter()
            .filter(|t| p.auto.contains(&t.id) && seen.insert(t.id.as_str()))
            .map(|t| t.id.clone())
            .collect()
    }

    /// What is worth lining up behind the queue.
    pub fn worth_playing(&self, tracks: Vec<Track>) -> Vec<Track> {
        tracks
            .into_iter()
            .filter(|t| !self.passes_over(t))
            .collect()
    }

    /// Takes out what is to be passed over and asks about the songs ahead. True when the
    /// queue is another one now.
    pub fn settle_queue(self: &Rc<Self>) -> bool {
        // The queue of a lounge is kept by the one who invited.
        if self.is_guest() {
            return false;
        }
        let mut changed = false;
        // First what may come back, as after a change of the settings.
        let back: Vec<_> = {
            let out = std::mem::take(&mut self.pass.borrow_mut().out);
            let (stay, back) = out.into_iter().partition(|(t, _)| self.passes_over(t));
            self.pass.borrow_mut().out = stay;
            back
        };
        for (t, before) in back {
            put_behind(&mut self.queue.borrow_mut(), t, before.as_deref());
            changed = true;
        }
        let gone: Vec<usize> = {
            let q = self.queue.borrow();
            let now = q.current_index;
            let round = q.shuffle || q.repeat == llm_core::RepeatMode::All;
            (0..q.items.len())
                .filter(|i| Some(*i) != now && (round || now.is_none_or(|n| *i > n)))
                .filter(|i| self.pass.borrow().auto.contains(&q.items[*i].id))
                .filter(|i| self.passes_over(&q.items[*i]))
                .collect()
        };
        for i in gone.into_iter().rev() {
            let mut q = self.queue.borrow_mut();
            let t = q.items[i].clone();
            let before = i.checked_sub(1).map(|b| q.items[b].id.clone());
            q.remove(i);
            let mut p = self.pass.borrow_mut();
            if !p.out.iter().any(|(o, _)| o.id == t.id) {
                p.out.insert(0, (t, before));
            }
            changed = true;
        }
        if changed {
            self.sync_queue();
            self.show_passed();
        }
        if self.set.borrow().ai_songs != AiSongs::Play {
            let ahead: Vec<String> = {
                let mut q = self.queue.borrow_mut();
                let next = q.peek_next().map(|t| t.id.clone());
                let from = q.current_index.map_or(0, |i| i + 1).min(q.items.len());
                let p = self.pass.borrow();
                let rest = q.items[from..].iter().map(|t| t.id.clone());
                next.into_iter()
                    .chain(rest)
                    .filter(|id| p.auto.contains(id))
                    .take(AHEAD)
                    .collect()
            };
            self.ask_ai(ahead);
        }
        changed
    }

    /// Finds out about songs, from what is stored or a few at a time from YouTube Music.
    fn ask_ai(&self, mut ids: Vec<String>) {
        {
            let mut p = self.pass.borrow_mut();
            let p = &mut *p;
            ids.retain(|id| !p.known.contains_key(id) && p.asking.insert(id.clone()));
        }
        if ids.is_empty() {
            return;
        }
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let mut left = vec![];
            let mut found = vec![];
            for id in ids {
                match back.db.as_ref().and_then(|d| d.ai_song(&id)) {
                    Some(ai) => found.push((id, ai)),
                    None if back.ytm.is_some() => left.push(id),
                    None => {}
                }
            }
            if !found.is_empty() {
                on_ui(move |app| app.heard_of(found));
            }
            let mut all = left.clone();
            while !left.is_empty() {
                let mut asked = tokio::task::JoinSet::new();
                for id in left.drain(..left.len().min(AT_ONCE)) {
                    let back = back.clone();
                    asked.spawn(async move {
                        let ytm = back.ytm.as_ref()?;
                        let ai = ytm.is_ai_song(&id).await.ok()?;
                        if let Some(d) = &back.db {
                            let _ = d.set_ai_song(&id, ai);
                        }
                        Some((id, ai))
                    });
                }
                let mut found = vec![];
                let mut failed = false;
                while let Some(one) = asked.join_next().await {
                    match one.ok().flatten() {
                        Some(one) => found.push(one),
                        None => failed = true,
                    }
                }
                all.retain(|id| !found.iter().any(|f| f.0 == *id));
                if !found.is_empty() {
                    on_ui(move |app| app.heard_of(found));
                }
                if failed {
                    // Not over a poor connection; the next song asks again.
                    break;
                }
            }
            on_ui(move |app| {
                let mut p = app.pass.borrow_mut();
                all.iter().for_each(|id| {
                    p.asking.remove(id);
                });
            });
        });
    }

    fn heard_of(self: &Rc<Self>, found: Vec<(String, bool)>) {
        {
            let mut p = self.pass.borrow_mut();
            for (id, ai) in found {
                p.asking.remove(&id);
                p.known.insert(id, ai);
            }
        }
        if self.settle_queue() {
            let next = self.queue.borrow_mut().peek_next().cloned();
            self.ready(next);
        }
        self.sweep_lists();
    }

    /// The songs that were passed over, below the queue.
    fn show_passed(&self) {
        let p = self.pass.borrow();
        let same = p.out.len() == self.passed_items.row_count()
            && p.out
                .iter()
                .zip(self.passed_items.iter())
                .all(|((t, _), i)| i.id == t.id.as_str());
        if same {
            return;
        }
        let items: Vec<Item> = p
            .out
            .iter()
            .map(|(t, _)| App::make_item(&track_to_js_item(t)))
            .collect();
        drop(p);
        if items.is_empty() {
            self.s().set_passed_open(false);
        }
        self.passed_items.set_vec(items);
        if self.s().get_passed_open() {
            self.want(ModelKey::Passed, 0, usize::MAX);
        }
    }

    pub fn open_passed(&self) {
        let open = !self.s().get_passed_open();
        self.s().set_passed_open(open);
        if open {
            self.want(ModelKey::Passed, 0, usize::MAX);
        }
    }

    pub fn passed_thumb(&self, i: usize) -> String {
        let p = self.pass.borrow();
        p.out
            .get(i)
            .and_then(|(t, _)| t.thumbnail_url.clone())
            .unwrap_or_default()
    }

    /// Back into the queue, and from now on never passed over.
    pub fn take_back(self: &Rc<Self>, i: usize) {
        let Some(id) = self.pass.borrow().out.get(i).map(|(t, _)| t.id.clone()) else {
            return;
        };
        self.change(|s| s.kept_songs.push(id.clone()));
        self.settle_queue();
        let at = self.queue.borrow().find(&id, None);
        self.queue_changed(at);
    }

    /// The artist of a song or a page is passed over from now on, or no longer.
    pub fn pass_artist(self: &Rc<Self>, name: &str, pic: &str) {
        let name = name.trim();
        let on = !self.is_passed(name);
        self.change(|s| {
            s.passed_artists.retain(|p| !same_name(p, name));
            if on {
                s.passed_artists.push(name.into());
            }
        });
        self.pass_changed(self.set.borrow().ai_songs == AiSongs::Hide);
        let what = if on {
            "ラジオや続きの曲で流しません"
        } else {
            "また流れるようにしました"
        };
        self.toast(what, name, pic);
    }

    pub fn is_passed(&self, name: &str) -> bool {
        let s = self.set.borrow();
        s.passed_artists.iter().any(|p| same_name(p, name))
    }

    /// The settings say something else now; `lists` when home may show other songs.
    pub fn pass_changed(self: &Rc<Self>, lists: bool) {
        self.settle_queue();
        self.queue_changed(None);
        let home = self.home_page.borrow().clone().filter(|_| lists);
        if let Some(home) = home {
            self.s().set_intro(false);
            self.show_home(&home);
        }
    }

    // ---- lists ----

    /// The results of a search are about to be shown anew.
    pub fn sweep_anew(&self) {
        let mut p = self.pass.borrow_mut();
        p.hidden.clear();
        p.reveal = std::mem::take(&mut p.reveal_next);
        self.s().set_search_hidden(0);
    }

    pub fn reveal_hidden(self: &Rc<Self>) {
        self.pass.borrow_mut().reveal_next = true;
        let shown = self.pages.borrow().shown.clone();
        self.render(shown, self.s().get_scroll_y());
    }

    /// Takes the songs off home and the search that are to be hidden.
    pub fn sweep_lists(self: &Rc<Self>) {
        if self.set.borrow().ai_songs != AiSongs::Hide {
            return;
        }
        let mut lists: Vec<(ModelKey, bool)> = vec![(ModelKey::Quick, false)];
        lists.extend((0..self.sections.row_count()).map(|i| (ModelKey::Rows(false, i), false)));
        if self.s().get_view() == "search" && !self.pass.borrow().reveal {
            lists.extend((0..self.page.row_count()).map(|i| (ModelKey::Rows(true, i), true)));
        }
        let mut unknown = vec![];
        for (key, search) in lists {
            let Some(model) = key.find(self) else {
                continue;
            };
            let songs = |i: &Item| matches!(i.kind.as_str(), "song" | "video");
            let mut gone = vec![];
            for (i, item) in model.iter().enumerate().filter(|(_, i)| songs(i)) {
                let Some(t) = self.known(&item).map(|v| js_item_to_track(&v)) else {
                    continue;
                };
                if self.passes_over(&t) {
                    gone.push(i);
                    if search {
                        self.pass.borrow_mut().hidden.insert(t.id);
                    }
                } else {
                    unknown.push(t.id);
                }
            }
            if gone.is_empty() {
                continue;
            }
            if search {
                let rows = gone.iter().filter_map(|i| model.row_data(*i));
                let keys: Vec<_> = rows.map(|r| place_key(&r.id, &r.place)).collect();
                self.unchoose(&keys);
            }
            take_rows(&model, &gone);
            // Pictures on their way are for places that others have now.
            let waits: Vec<usize> = (0..model.row_count())
                .filter(|i| model.row_data(*i).is_some_and(|r| r.asked && !r.ready))
                .collect();
            for i in waits {
                if let Some(mut row) = model.row_data(i) {
                    row.asked = false;
                    model.set_row_data(i, row);
                    self.want(key, i, 1);
                }
            }
        }
        let n = self.pass.borrow().hidden.len();
        self.s().set_search_hidden(n as i32);
        self.ask_ai(unknown);
    }
}

fn take_rows(model: &ModelRc<Item>, gone: &[usize]) {
    if let Some(m) = model.as_any().downcast_ref::<VecModel<Item>>() {
        gone.iter().rev().for_each(|i| {
            m.remove(*i);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(ids: &str, now: usize) -> QueueState {
        let mut q = QueueState::new();
        q.items = ids.chars().map(song).collect();
        q.current_index = Some(now);
        q
    }
    fn song(id: char) -> Track {
        js_item_to_track(
            &serde_json::json!({ "id": id.to_string(), "title": "", "artistName": "" }),
        )
    }
    fn ids(q: &QueueState) -> String {
        q.items.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn only_what_nobody_chose_is_automatic() {
        for list in [
            None,
            Some(""),
            Some("RDAMVMabc"),
            Some("RDTMAK5uy"),
            Some("VLRDMM"),
        ] {
            assert!(automatic(list), "{list:?}");
        }
        for list in [
            "PLabc",
            "OLAK5uy",
            "RDCLAK5uy",
            "VLRDCLAK5uy",
            "LM",
            "MPREb",
        ] {
            assert!(!automatic(Some(list)), "{list}");
        }
    }

    #[test]
    fn an_artist_is_found_among_several() {
        let by = |names: &[&str], who: &str| {
            is_by(
                &names.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
                who,
            )
        };
        assert!(by(&["Ado"], "ado "));
        assert!(by(&["Ado, 初音ミク"], "初音ミク"));
        assert!(by(&["Tyler, The Creator"], "Tyler, The Creator"));
        assert!(!by(&["Adonis"], "Ado"));
        assert!(!by(&[], "Ado"));
    }

    #[test]
    fn a_song_comes_back_to_its_place_but_not_into_the_past() {
        let mut q = queue("abcd", 1);
        assert_eq!(put_behind(&mut q, song('x'), Some("c")), 3);
        assert_eq!(ids(&q), "abcxd");
        assert_eq!(put_behind(&mut q, song('y'), Some("a")), 2);
        assert_eq!(put_behind(&mut q, song('z'), Some("gone")), 2);
        assert_eq!(ids(&q), "abzycxd");
        assert_eq!(q.current().unwrap().id, "b");
    }
}
