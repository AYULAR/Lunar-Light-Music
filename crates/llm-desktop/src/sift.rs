//! Looking for songs in the open playlist, and the order it is shown in. Nothing of it
//! reaches YouTube Music.
use std::rc::Rc;

use serde_json::{json, Value};

use crate::{is_song, js_item_to_track, text, App};

pub const ORDERS: [&str; 4] = ["元の順", "曲名順", "歌手順", "短い順"];

#[derive(Default)]
pub struct Sift {
    pub query: String,
    pub order: usize,
}

/// The same for wide and narrow, large and small letters, and both kinds of kana.
fn plain(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn singer(v: &Value) -> String {
    js_item_to_track(v).artists_display()
}

impl Sift {
    /// All songs are shown, in the playlist's own order.
    pub fn is_plain(&self) -> bool {
        self.order == 0 && self.query.trim().is_empty()
    }

    fn view(&self, songs: &[Value]) -> Vec<Value> {
        let words = plain(&self.query);
        let words: Vec<&str> = words.split_whitespace().collect();
        let mut out: Vec<Value> = songs
            .iter()
            .filter(|v| {
                let all = plain(&format!("{} {}", text(v, "title"), singer(v)));
                words.iter().all(|w| all.contains(w))
            })
            .cloned()
            .collect();
        match self.order {
            1 => out.sort_by_cached_key(|v| plain(text(v, "title"))),
            2 => out.sort_by_cached_key(|v| plain(&singer(v))),
            3 => out.sort_by_key(|v| js_item_to_track(v).duration_secs.unwrap_or(u64::MAX)),
            _ => {}
        }
        out
    }
}

impl App {
    /// Whether the open page is a list of songs that can be looked through.
    pub fn sync_sift(&self) {
        let songs = self.page_songs().len();
        let s = self.s();
        s.set_sift_shown(self.open_list_id().is_some() && songs > 1);
        s.set_sift_order(ORDERS[self.sift.borrow().order].into());
    }

    /// All songs of the open page, in its own order.
    pub fn page_songs(&self) -> Vec<Value> {
        let p = self.pages.borrow();
        let sections = p.shown["sections"].as_array().into_iter().flatten();
        sections
            .flat_map(|s| s["items"].as_array().into_iter().flatten())
            .filter(|v| is_song(v))
            .cloned()
            .collect()
    }

    /// The songs of the open playlist as they are on the screen.
    pub fn seen_songs(&self) -> Vec<Value> {
        self.sift.borrow().view(&self.page_songs())
    }

    pub fn sift_reset(&self) {
        *self.sift.borrow_mut() = Sift::default();
        self.s().set_sift_query("".into());
        self.s().set_sift_shown(false);
    }

    pub fn sift_by(self: &Rc<Self>, query: Option<String>, order: Option<usize>) {
        {
            let mut s = self.sift.borrow_mut();
            if let Some(q) = query {
                s.query = q;
            }
            if let Some(o) = order {
                s.order = o.min(ORDERS.len() - 1);
            }
        }
        self.sync_sift();
        self.sift_page();
        self.ui.invoke_page_jump(0.);
    }

    /// Puts what was looked for into the list.
    pub fn sift_page(&self) {
        let seen = self.seen_songs();
        let title = match (seen.len(), self.sift.borrow().query.trim()) {
            (_, "") => "収録曲".to_string(),
            (0, _) => "見つかりませんでした".to_string(),
            (n, _) => format!("{n}曲が見つかりました"),
        };
        self.fill_list(&json!([{ "title": title, "items": seen }]));
        self.sync_arrange();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, secs: u64) -> Value {
        json!({ "kind": "song", "id": title, "title": title, "artistName": artist, "durationSecs": secs })
    }

    fn titles(query: &str, order: usize) -> Vec<String> {
        let all = [
            song("ロマンス", "ＡＢＣ", 200),
            song("アイドル", "YOASOBI", 100),
            song("あの夢をなぞって", "yoasobi", 300),
        ];
        let query = query.to_string();
        let seen = Sift { query, order }.view(&all);
        seen.iter().map(|v| text(v, "title").to_string()).collect()
    }

    #[test]
    fn letters_of_any_kind_find_a_song() {
        assert_eq!(titles("ろまんす abc", 0), ["ロマンス"]);
        assert_eq!(titles("ＹＯＡＳＯＢＩ", 0).len(), 2);
        assert!(titles("yoasobi ロマンス", 0).is_empty());
        assert_eq!(titles(" ", 0).len(), 3);
    }

    #[test]
    fn both_kinds_of_kana_sort_together() {
        assert_eq!(titles("", 1), ["アイドル", "あの夢をなぞって", "ロマンス"]);
        assert_eq!(titles("", 3), ["アイドル", "ロマンス", "あの夢をなぞって"]);
        assert_eq!(titles("", 2)[0], "ロマンス");
    }
}
