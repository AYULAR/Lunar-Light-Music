//! Makes the sections of the home page out of what the account and the history give.
//!
//! Builds Home the way YouTube Music does: quick picks and shelves that grow
//! out of what was played, followed by YouTube Music's own feed.

use std::collections::HashSet;

use llm_core::Track;
use llm_storage::PlayedTrack;
use serde_json::{json, Value};

use crate::track_to_js_item;

const QUICK_PICKS: usize = 8;
const SONG_ROWS: usize = 10;
const CARDS: usize = 10;

/// Shelves related to one track the person played.
pub struct RelatedShelves {
    pub seed: Track,
    pub shelves: Vec<Value>,
}

fn items_of(section: &Value) -> &[Value] {
    section["items"].as_array().map_or(&[], |v| v.as_slice())
}

fn is_song(item: &Value) -> bool {
    matches!(item["kind"].as_str(), Some("song" | "video"))
}

fn all_kind(section: &Value, kind: &str) -> bool {
    let items = items_of(section);
    !items.is_empty() && items.iter().all(|i| i["kind"] == kind)
}

/// Up to three tracks to recommend from: the latest one, then the most played,
/// each by a different artist.
pub fn pick_seeds(played: &[PlayedTrack]) -> Vec<Track> {
    let mut by_plays: Vec<&PlayedTrack> = played.iter().skip(1).collect();
    by_plays.sort_by_key(|p| std::cmp::Reverse(p.plays));
    let mut artists = HashSet::new();
    played
        .first()
        .into_iter()
        .chain(by_plays)
        .filter(|p| artists.insert(p.track.artists_display()))
        .take(3)
        .map(|p| p.track.clone())
        .collect()
}

/// YouTube Music prints a small line above some shelf titles ("他の動画" over an artist's
/// name). Without it the title alone does not say why the shelf is there. Over "listen
/// again" the line is only the account's name, which is left out.
pub fn with_straplines(mut sections: Vec<Value>, account: &str) -> Vec<Value> {
    for s in &mut sections {
        let strapline = s["strapline"].as_str().unwrap_or("");
        let title = s["title"].as_str().unwrap_or("");
        if !strapline.is_empty() && strapline != account && title != "もう一度聴く" {
            s["title"] = json!(format!("{strapline}：{title}"));
        }
    }
    sections
}

/// Signed in, the feed is already personal: its own quick picks become the tiles on top.
pub fn split_quick_picks(mut sections: Vec<Value>) -> (Vec<Value>, Vec<Value>) {
    let named = sections.iter().position(|s| {
        let title = s["title"].as_str().unwrap_or("").to_lowercase();
        title.contains("クイック") || title.contains("quick picks")
    });
    let songs = || {
        sections
            .iter()
            .position(|s| items_of(s).len() >= 4 && items_of(s).iter().all(is_song))
    };
    let Some(at) = named.or_else(songs) else {
        return (Vec::new(), sections);
    };
    let mut picks = items_of(&sections[at]).to_vec();
    let rest = picks.split_off(picks.len().min(QUICK_PICKS));
    if rest.is_empty() {
        sections.remove(at);
    } else {
        sections[at] = json!({ "title": "おすすめの曲", "items": rest });
    }
    (picks, sections)
}

/// Signed out, the recommendations come from the play history on this device.
pub fn build_guest_page(
    played: &[PlayedTrack],
    related: Vec<RelatedShelves>,
    home: Vec<Value>,
    explore: Vec<Value>,
    has_more: bool,
) -> Value {
    let mut seen: HashSet<String> = HashSet::new();
    let mut sections = Vec::new();

    let again: Vec<Value> = played
        .iter()
        .take(6)
        .map(|p| track_to_js_item(&p.track))
        .collect();
    seen.extend(played.iter().take(6).map(|p| p.track.id.clone()));

    // Take turns between the seeds so one artist does not fill the top.
    let song_lists: Vec<&[Value]> = related
        .iter()
        .filter_map(|r| {
            r.shelves
                .iter()
                .map(items_of)
                .find(|items| !items.is_empty() && items.iter().all(is_song))
        })
        .collect();
    let mut songs = Vec::new();
    for i in 0..song_lists.iter().map(|l| l.len()).max().unwrap_or(0) {
        for list in &song_lists {
            if let Some(item) = list.get(i) {
                if seen.insert(item["id"].as_str().unwrap_or("").to_string()) {
                    songs.push(item.clone());
                }
            }
        }
    }
    let more_songs = songs.split_off(songs.len().min(QUICK_PICKS));
    let mut quick_picks = songs;

    if !again.is_empty() {
        sections.push(json!({ "title": "もう一度聴く", "items": again }));
    }
    let mut push = |title: &str, items: &[Value], seen: &mut HashSet<String>| {
        let limit = if items.iter().all(is_song) {
            SONG_ROWS
        } else {
            CARDS
        };
        let items: Vec<Value> = items
            .iter()
            .filter(|i| seen.insert(i["id"].as_str().unwrap_or("").to_string()))
            .take(limit)
            .cloned()
            .collect();
        if !items.is_empty() {
            sections.push(json!({ "title": title, "items": items }));
        }
    };
    for r in &related {
        let artist = r.seed.artists_display();
        for s in &r.shelves {
            if all_kind(s, "artist") {
                push(
                    &format!("{artist}に似ているアーティスト"),
                    items_of(s),
                    &mut seen,
                );
            } else if all_kind(s, "playlist") {
                push(
                    &format!("{artist}が好きな人へのプレイリスト"),
                    items_of(s),
                    &mut seen,
                );
            }
        }
    }
    // These were marked as seen while the turns were taken.
    push("おすすめの曲", &more_songs, &mut HashSet::new());
    for s in with_straplines(home, "")
        .iter()
        .chain(&with_straplines(explore, ""))
    {
        if quick_picks.is_empty() && items_of(s).iter().all(is_song) {
            // Nothing played yet: start with what the public feed offers.
            quick_picks = items_of(s).iter().take(QUICK_PICKS).cloned().collect();
            seen.extend(
                quick_picks
                    .iter()
                    .filter_map(|i| i["id"].as_str().map(String::from)),
            );
        }
        push(s["title"].as_str().unwrap_or(""), items_of(s), &mut seen);
    }

    json!({
        "title": "ホーム", "subtitle": "", "thumbnail": "", "kind": "home",
        "quickPicks": quick_picks, "hasMore": has_more, "sections": sections
    })
}
