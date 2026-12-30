//! Several songs of a list at once: choosing them with Ctrl and Shift, and what is done with
//! them. And the order of an own playlist, whose songs can be dragged.
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::Value;
use slint::{Model, ModelRc};

use crate::pages::place_key;
use crate::{is_song, js_item_to_track, text, App, Item, ModelKey};

#[derive(Default)]
pub struct Choice {
    /// The chosen songs, by [`place_key`].
    keys: HashSet<String>,
    /// The song pressed last without Shift, and what was chosen then: a press with Shift
    /// adds all songs between the two, and another one takes its place.
    anchor: Option<String>,
    base: HashSet<String>,
}

impl Choice {
    pub fn has(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    /// `list`: all songs in sight, in their order.
    fn press(&mut self, list: &[String], key: String, range: bool) {
        let at = |k: &String| list.iter().position(|l| l == k);
        let ends = self.anchor.as_ref().and_then(at).zip(at(&key));
        if let (true, Some((a, b))) = (range, ends) {
            self.keys = self.base.clone();
            self.keys.extend(list[a.min(b)..=a.max(b)].iter().cloned());
            return;
        }
        if !self.keys.remove(&key) {
            self.keys.insert(key.clone());
        }
        self.anchor = Some(key);
        self.base = self.keys.clone();
    }
}

fn key_of(v: &Value) -> String {
    place_key(text(v, "id"), text(v, "setVideoId"))
}

/// The songs in few words, for a notice.
pub fn named(songs: &[Value]) -> String {
    let first = songs.first().map_or("", |v| text(v, "title"));
    match songs.len() {
        0 | 1 => first.into(),
        n => format!("{first} ほか{}曲", n - 1),
    }
}

/// Puts one entry of a list to another place.
fn shifted<T>(list: &mut Vec<T>, from: usize, to: usize) {
    let it = list.remove(from);
    list.insert(to, it);
}

impl App {
    /// The lists with songs on the page, from the top.
    fn row_lists(&self) -> Vec<ModelRc<Item>> {
        let backs = ModelRc::from(self.backs.clone() as Rc<dyn Model<Data = Item>>);
        std::iter::once(backs)
            .chain(self.page.iter().map(|sec| sec.rows))
            .collect()
    }

    /// The songs in sight, by their keys.
    fn song_keys(&self) -> Vec<String> {
        let mut keys = vec![];
        for rows in self.row_lists() {
            let songs = rows.iter().filter(is_song_row);
            keys.extend(songs.map(|r| place_key(&r.id, &r.place)));
        }
        keys
    }

    pub fn choose(self: &Rc<Self>, item: Item, range: bool) {
        let s = self.s();
        if s.get_view() == "home" || !is_song_row(&item) {
            if !s.get_choosing() {
                self.open(item);
            }
            return;
        }
        // Keys such as Escape are for the list from here on.
        self.ui.invoke_blur();
        // A notice would push the buttons aside, and let them back while one is aimed at.
        if !s.get_choosing() && !s.get_toast_undo() {
            s.set_toast_open(false);
        }
        let key = place_key(&item.id, &item.place);
        self.choice
            .borrow_mut()
            .press(&self.song_keys(), key, range);
        self.show_choice();
    }

    pub fn choose_all(&self) {
        let mut keys = self.song_keys();
        if !self.s().get_duo_open() {
            // The karaoke comes first and is folded away.
            keys.drain(..self.backs.row_count().min(keys.len()));
        }
        {
            let mut c = self.choice.borrow_mut();
            c.keys.extend(keys);
            c.base = c.keys.clone();
        }
        self.show_choice();
    }

    pub fn choose_none(&self) {
        if !self.choice.borrow().keys.is_empty() {
            *self.choice.borrow_mut() = Choice::default();
            self.show_choice();
        }
    }

    /// Marks the rows of the chosen songs.
    fn show_choice(&self) {
        {
            let mut c = self.choice.borrow_mut();
            if c.keys.is_empty() {
                *c = Choice::default();
            }
            for rows in self.row_lists() {
                for i in 0..rows.row_count() {
                    let Some(mut row) = rows.row_data(i) else {
                        continue;
                    };
                    let on = is_song_row(&row) && c.has(&place_key(&row.id, &row.place));
                    if row.chosen != on {
                        row.chosen = on;
                        rows.set_row_data(i, row);
                    }
                }
            }
        }
        self.count_choice();
    }

    /// The page has new contents: what is not there any more is not chosen either.
    pub fn renew_choice(&self) {
        {
            let there = self.page_items.borrow();
            let mut c = self.choice.borrow_mut();
            c.keys.retain(|k| there.contains_key(k));
            c.base.retain(|k| there.contains_key(k));
        }
        self.count_choice();
    }

    /// Songs taken off the page by themselves are not chosen any more.
    pub fn unchoose(&self, keys: &[String]) {
        {
            let mut c = self.choice.borrow_mut();
            for k in keys {
                c.keys.remove(k);
                c.base.remove(k);
            }
        }
        self.count_choice();
    }

    fn count_choice(&self) {
        self.s().set_chosen(self.choice.borrow().keys.len() as i32);
    }

    /// The chosen songs in the order of the screen; those not in sight just now come after.
    fn chosen_songs(&self) -> Vec<Value> {
        let c = self.choice.borrow();
        let there = self.page_items.borrow();
        let mut seen = HashSet::new();
        self.song_keys()
            .into_iter()
            .chain(self.page_songs().iter().map(key_of))
            .filter(|k| c.has(k) && seen.insert(k.clone()))
            .filter_map(|k| there.get(&k).cloned())
            .collect()
    }

    /// The menu of a chosen song is one for all of them.
    pub fn is_chosen(&self, v: &Value) -> bool {
        self.choice.borrow().has(&key_of(v))
    }

    pub fn chosen_do(self: &Rc<Self>, what: &str) {
        let songs = self.chosen_songs();
        let Some(first) = songs.first() else {
            return self.choose_none();
        };
        let pic = text(first, "thumbnail");
        // In a lounge the queue is everyone's.
        if matches!(what, "next" | "queue") && self.in_lounge() {
            let next = what == "next";
            let may = self.may_add();
            self.lounge_adds(songs.iter().map(js_item_to_track).collect(), next);
            if may {
                let title = if next {
                    "次に再生に追加しました"
                } else {
                    "キューに追加しました"
                };
                self.toast(title, &named(&songs), pic);
            }
            return self.choose_none();
        }
        match what {
            "next" => {
                let mut at = None;
                for v in songs.iter().rev() {
                    let i = self.queue.borrow_mut().play_next(js_item_to_track(v));
                    at = Some(i);
                }
                self.queue_changed(at);
                self.toast("次に再生に追加しました", &named(&songs), pic);
            }
            "queue" => {
                let at = self.queue.borrow().items.len();
                for v in &songs {
                    self.queue.borrow_mut().enqueue_end(js_item_to_track(v));
                }
                self.queue_changed(Some(at));
                self.toast("キューに追加しました", &named(&songs), pic);
            }
            // They stay chosen until the playlists are, too.
            "list" => return self.ask_pick(songs),
            _ => {
                self.choose_none();
                return self.drop_from_list(&songs);
            }
        }
        self.choose_none();
    }

    // ---- a playlist's own order ----

    /// Whether the songs can be dragged: an own playlist, all of it, in its own order.
    pub fn sync_arrange(&self) {
        let on =
            self.list_is_own() && self.sift.borrow().is_plain() && self.page.row_count() == 1 && {
                let p = self.pages.borrow();
                let songs = p.shown["sections"][0]["items"].as_array();
                let songs = songs.map_or(&[][..], |a| a);
                let mut seen = HashSet::new();
                songs.len() > 1
                    && songs.iter().all(|v| {
                        let place = text(v, "setVideoId");
                        is_song(v) && !place.is_empty() && seen.insert(place)
                    })
            };
        self.s().set_can_arrange(on);
    }

    /// The place of the entry behind this one.
    pub fn place_behind(&self, i: usize) -> Option<String> {
        let p = self.pages.borrow();
        let next = &p.shown["sections"][0]["items"][i + 1];
        Some(text(next, "setVideoId").to_string()).filter(|s| !s.is_empty())
    }

    pub fn place_at(&self, place: &str) -> Option<usize> {
        let p = self.pages.borrow();
        let songs = p.shown["sections"][0]["items"].as_array()?;
        songs.iter().position(|v| text(v, "setVideoId") == place)
    }

    /// Moves a song on the screen; the rows stay and get new contents.
    pub fn shift_song(&self, from: usize, to: usize) {
        {
            let mut p = self.pages.borrow_mut();
            if let Some(songs) = p.shown["sections"][0]["items"].as_array_mut() {
                shifted(songs, from, to);
            }
            let first = p.shown["sections"][0]["items"][0].clone();
            p.shown["playAll"] = first;
        }
        let Some(sec) = self.page.row_data(0) else {
            return;
        };
        let (low, high) = (from.min(to), from.max(to));
        let mut rows: Vec<Item> = (low..=high).filter_map(|i| sec.rows.row_data(i)).collect();
        shifted(&mut rows, from - low, to - low);
        for (i, mut row) in rows.into_iter().enumerate() {
            // A picture on its way finds its row by its place, which is another one now.
            row.asked = row.ready;
            sec.rows.set_row_data(low + i, row);
        }
        let (first, count) = self.page_seen.get();
        self.want(ModelKey::Rows(true, 0), first, count);
    }
}

fn is_song_row(r: &Item) -> bool {
    matches!(r.kind.as_str(), "song" | "video")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(c: &Choice) -> String {
        let mut k: Vec<&str> = c.keys.iter().map(|k| k.as_str()).collect();
        k.sort();
        k.concat()
    }

    #[test]
    fn shift_reaches_from_the_last_song_pressed_without_it() {
        let list: Vec<String> = "abcdefgh".chars().map(String::from).collect();
        let mut c = Choice::default();
        c.press(&list, "h".into(), false);
        c.press(&list, "c".into(), false);
        c.press(&list, "f".into(), true);
        assert_eq!(chosen(&c), "cdefh");
        // Another end takes the place of the first one.
        c.press(&list, "a".into(), true);
        assert_eq!(chosen(&c), "abch");
        c.press(&list, "b".into(), false);
        assert_eq!(chosen(&c), "ach");
    }

    #[test]
    fn shift_alone_chooses_one_song() {
        let list = vec!["a".to_string(), "b".into()];
        let mut c = Choice::default();
        c.press(&list, "b".into(), true);
        assert_eq!(chosen(&c), "b");
    }

    #[test]
    fn a_song_moves_both_ways() {
        let mut l: Vec<char> = "abcde".chars().collect();
        shifted(&mut l, 1, 3);
        assert_eq!(l.iter().collect::<String>(), "acdbe");
        shifted(&mut l, 3, 1);
        assert_eq!(l.iter().collect::<String>(), "abcde");
    }
}
