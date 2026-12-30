//! The original of a song beside its karaoke, on the page that compares recordings.
use llm_core::Track;
use llm_ytm::SameSong;
use serde_json::{json, Value};
use slint::{Image, Model};

use crate::art;
use crate::backdrop::{self, Pixels};
use crate::{on_ui, text, track_to_js_item, App, Duo, ModelKey};

/// Side of the picture on a card.
const ART: f32 = 96.;
/// Size of the blurred picture behind a card, which is drawn larger.
const BACK: (u32, u32) = (120, 48);

/// What the page needs for the two cards, or null where no version without singing is known.
pub fn of_page(this: &Track, found: &SameSong) -> Value {
    if found.backings.is_empty() {
        return Value::Null;
    }
    let known = found.is_original || found.original.is_some();
    let left = found.original.as_ref().unwrap_or(this);
    let backings: Vec<Value> = found
        .backings
        .iter()
        .map(|b| {
            let mut v = track_to_js_item(&b.track);
            v["label"] = match (b.official, b.guide) {
                (true, _) => "カラオケ・公式",
                (_, Some(true)) => "カラオケ・ガイドあり",
                (_, Some(false)) => "カラオケ・ガイドなし",
                _ => "カラオケ",
            }
            .into();
            v
        })
        .collect();
    json!({ "left": track_to_js_item(left), "label": if known { "原曲" } else { "この曲" }, "backings": backings })
}

/// The picture out of focus, for behind the words.
fn soft(img: &image::RgbImage) -> Pixels {
    let (w, h) = BACK;
    let mut out = backdrop::rounded(img, w, h, 0.);
    let mut px: Vec<backdrop::Rgb> = out
        .as_slice()
        .iter()
        .map(|p| [p.r as f32, p.g as f32, p.b as f32])
        .collect();
    backdrop::blur(&mut px, w as usize, h as usize, 9.);
    for (o, c) in out.make_mut_slice().iter_mut().zip(&px) {
        [o.r, o.g, o.b, o.a] = [c[0] as u8, c[1] as u8, c[2] as u8, 255];
    }
    out
}

impl App {
    /// Puts the two cards on the page, or takes them off.
    pub fn show_duo(&self, page: &Value) {
        let duo = &page["duo"];
        self.s().set_duo_open(false);
        let backings = duo["backings"].as_array().map_or(&[][..], |a| a);
        self.backs.set_vec(
            backings
                .iter()
                .map(|v| self.page_item(v))
                .collect::<Vec<_>>(),
        );
        if backings.is_empty() {
            self.duo.set_vec(vec![]);
            return;
        }
        let playing = self.s().get_id();
        let at = backings
            .iter()
            .position(|v| text(v, "id") == playing.as_str());
        let left = self.card(
            &duo["left"],
            text(duo, "label"),
            text(&duo["left"], "title"),
        );
        let right = &backings[at.unwrap_or(0)];
        let right = self.card(right, text(right, "label"), text(page, "title"));
        self.duo.set_vec(vec![left, right]);
        self.duo_art(0);
        self.duo_art(1);
    }

    fn card(&self, v: &Value, label: &str, title: &str) -> Duo {
        Duo {
            item: self.page_item(v),
            label: label.into(),
            title: title.into(),
            by: text(v, "artistName").into(),
            voiceless: v["label"].is_string(),
            art: Image::default(),
            back: Image::default(),
            ready: false,
        }
    }

    /// The one that is played from the list takes the place on the card.
    pub fn choose_backing(&self, v: &Value) {
        let id = text(v, "id");
        let Some(now) = self.duo.row_data(1).filter(|d| d.item.id != id) else {
            return;
        };
        if self.backs.iter().any(|b| b.id == id) {
            self.duo
                .set_row_data(1, self.card(v, text(v, "label"), &now.title));
            self.duo_art(1);
        }
    }

    pub fn want_backs(&self) {
        self.want(ModelKey::Backs, 0, usize::MAX);
    }

    fn duo_art(&self, i: usize) {
        let Some(card) = self.duo.row_data(i) else {
            return;
        };
        let url = self
            .known(&card.item)
            .map(|v| text(&v, "thumbnail").to_string())
            .unwrap_or_default();
        if url.is_empty() {
            return;
        }
        let (art, scale, id) = (self.back.art.patient(), self.scale(), card.item.id);
        let id = id.to_string();
        self.back.rt.spawn(async move {
            let side = (ART * scale).round() as u32;
            let Some(img) = art.picture(&art::large(&url, side)).await else {
                return;
            };
            let made = tokio::task::spawn_blocking(move || {
                let img = art::cropped(&img);
                (backdrop::rounded(&img, side, side, 12. * scale), soft(&img))
            });
            let Ok((art, back)) = made.await else { return };
            on_ui(move |app| {
                if let Some(mut d) = app.duo.row_data(i).filter(|d| d.item.id == id.as_str()) {
                    d.art = Image::from_rgba8(art);
                    d.back = Image::from_rgba8(back);
                    d.ready = true;
                    app.duo.set_row_data(i, d);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js_item_to_track;

    fn track(id: &str) -> Track {
        js_item_to_track(&json!({ "id": id, "title": "夜のしおり", "artistName": "作者A" }))
    }

    #[test]
    fn the_left_card_says_only_what_is_known() {
        let label = |found: SameSong| of_page(&track("this"), &found);
        assert!(label(SameSong::default()).is_null());
        let with = |original: Option<Track>, is_original| SameSong {
            original,
            is_original,
            backings: vec![llm_ytm::Backing {
                track: track("k"),
                official: false,
                guide: Some(false),
                named: true,
            }],
            ..Default::default()
        };
        let v = label(with(Some(track("first")), false));
        assert_eq!(
            (text(&v["left"], "id"), text(&v, "label")),
            ("first", "原曲")
        );
        assert_eq!(text(&v["backings"][0], "label"), "カラオケ・ガイドなし");
        let v = label(with(None, true));
        assert_eq!(
            (text(&v["left"], "id"), text(&v, "label")),
            ("this", "原曲")
        );
        let v = label(with(None, false));
        assert_eq!(
            (text(&v["left"], "id"), text(&v, "label")),
            ("this", "この曲")
        );
    }
}
