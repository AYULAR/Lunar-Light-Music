//! The official music video of a song. The search of YouTube Music mostly leaves it out, so
//! YouTube itself is asked; what comes has to be by the singer's own, verified channel.
//! A wrong video is worse than none.
use llm_core::Track;
use rustypipe::client::ClientType;
use rustypipe::param::{Country, Language};
use serde_json::{json, Value};

use crate::cookies::extract_runs_text;
use crate::covers::{name_in, other_kind, same_singer, same_version};
use crate::song_name::song_names;
use crate::YtmClient;

/// The filter of the search for videos only.
const VIDEOS: &str = "EgIQAQ==";

struct Found {
    id: String,
    name: String,
    /// The channel, or all of them where more than one put it up.
    by: String,
    /// It carries the mark of an artist or of a known channel.
    verified: bool,
    secs: u64,
}

/// "3:46" or "1:04:02"; none for what is live.
fn seconds(t: &str) -> Option<u64> {
    t.split(':')
        .try_fold(0, |all, n| Some(all * 60 + n.parse::<u64>().ok()?))
}

/// Finds the videos at any depth, in order. `rustypipe` leaves out the channel of those that
/// two put up together, which is why this is read here.
fn collect(v: &Value, out: &mut Vec<Found>) {
    match v {
        Value::Array(list) => list.iter().for_each(|v| collect(v, out)),
        Value::Object(map) => match map.get("videoRenderer") {
            Some(v) => out.extend(video(v)),
            None => map.values().for_each(|v| collect(v, out)),
        },
        _ => {}
    }
}

fn video(v: &Value) -> Option<Found> {
    let badges = v["ownerBadges"].as_array();
    Some(Found {
        id: v["videoId"].as_str()?.into(),
        name: extract_runs_text(v.get("title")),
        by: extract_runs_text(v.get("ownerText")),
        verified: badges.into_iter().flatten().any(|b| {
            b["metadataBadgeRenderer"]["style"]
                .as_str()
                .is_some_and(|s| s.starts_with("BADGE_STYLE_TYPE_VERIFIED"))
        }),
        secs: seconds(v["lengthText"]["simpleText"].as_str()?)?,
    })
}

/// Whether the track is a video itself: only those have a picture of a video as their cover.
pub fn is_video(t: &Track) -> bool {
    t.thumbnail_url
        .as_ref()
        .is_some_and(|u| u.contains("ytimg.com/vi"))
}

/// Shows little more than words or a still picture.
fn plain_picture(title: &str) -> bool {
    let t = title.to_lowercase();
    ["lyric", "歌詞", "audio", "visualizer"]
        .iter()
        .any(|w| t.contains(w))
}

/// The first that is the song's video, one with only its words last.
fn pick(found: &[Found], song: &Track) -> Option<Track> {
    let mut names = song_names(&song.title, &song.artists_display());
    if names.is_empty() {
        // The song is called like its singer.
        names.push(song.title.clone());
    }
    let length = song.duration_secs.filter(|d| *d > 0)?;
    let fits = |v: &&Found| {
        v.verified
            && song.artists.iter().any(|a| same_singer(a, &v.by))
            // Videos often have an opening and an end that the song lacks.
            && v.secs * 10 >= length * 8
            && v.secs * 10 <= length * 17
            && !other_kind(&v.name, &song.title)
            && same_version(&v.name, &song.title)
            && name_in(&v.name, &names).is_some()
    };
    let all: Vec<&Found> = found.iter().filter(fits).collect();
    let best = all
        .iter()
        .find(|v| !plain_picture(&v.name))
        .or_else(|| all.first())?;
    Some(Track {
        id: best.id.clone(),
        duration_secs: Some(best.secs),
        ..song.clone()
    })
}

impl YtmClient {
    /// The song as its official video: with the id and the length of that.
    pub async fn official_video(&self, song: &Track) -> Result<Option<Track>, String> {
        let query = format!("{} {}", song.artists_display(), song.title);
        let answer = self
            .query()
            .lang(Language::Ja)
            .country(Country::Jp)
            .raw(
                ClientType::Desktop,
                "search",
                &json!({ "query": query, "params": VIDEOS }),
            )
            .await
            .map_err(|e| e.to_string())?;
        let answer: Value = serde_json::from_str(&answer).map_err(|e| e.to_string())?;
        let mut found = Vec::new();
        collect(&answer["contents"], &mut found);
        Ok(pick(&found, song))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, by: &[&str], secs: u64) -> Track {
        Track {
            id: "song".into(),
            title: title.into(),
            artists: by.iter().map(|a| a.to_string()).collect(),
            artist_id: None,
            album: None,
            album_id: None,
            duration_secs: Some(secs),
            thumbnail_url: Some("https://lh3.googleusercontent.com/a".into()),
        }
    }

    fn video(id: &str, name: &str, by: &str, secs: u32, badge: &str) -> Found {
        let badge = json!({ "metadataBadgeRenderer": { "style": badge } });
        let answer = json!({ "a": [{ "videoRenderer": {
            "videoId": id,
            "title": { "runs": [{ "text": name }] },
            "ownerText": { "runs": [{ "text": by }] },
            "ownerBadges": [badge],
            "lengthText": { "simpleText": format!("{}:{:02}", secs / 60, secs % 60) },
        } }] });
        let mut out = Vec::new();
        collect(&answer, &mut out);
        out.remove(0)
    }

    const ARTIST: &str = "BADGE_STYLE_TYPE_VERIFIED_ARTIST";

    #[test]
    fn the_official_video_is_found() {
        let id = |found: &[Found], s: &Track| pick(found, s).map(|t| t.id);
        let idol = [
            video(
                "live",
                "YOASOBI「アイドル」from『YOASOBI 5th ANNIVERSARY DOME LIVE 2024』",
                "YOASOBI、Echoes",
                290,
                ARTIST,
            ),
            video(
                "mv",
                "YOASOBI「アイドル」 Official Music Video",
                "YOASOBI、Echoes",
                226,
                ARTIST,
            ),
            video(
                "op",
                "【推しの子】ノンクレジットオープニング｜YOASOBI「アイドル」",
                "TVアニメ【推しの子】公式チャンネル",
                91,
                "",
            ),
        ];
        assert_eq!(
            id(&idol, &song("アイドル", &["YOASOBI"], 214)),
            Some("mv".into())
        );
        // Another song of the singer has none among these.
        assert_eq!(id(&idol, &song("群青", &["YOASOBI"], 248)), None);
        let show = [
            video("other", "【Ado】唱 Another Story", "Ado", 191, ARTIST),
            video("words", "Ado「唱」歌詞", "Ado", 190, ARTIST),
            video("mv", "【Ado】 唱", "Ado", 190, ARTIST),
        ];
        assert_eq!(id(&show, &song("唱", &["Ado"], 193)), Some("mv".into()));
        assert_eq!(
            id(&show[..2], &song("唱", &["Ado"], 193)),
            Some("words".into())
        );
        let rabbit = [video(
            "mv",
            "DECO*27 - ラビットホール feat. 初音ミク",
            "DECO*27",
            163,
            ARTIST,
        )];
        assert_eq!(
            id(
                &rabbit,
                &song("ラビットホール", &["DECO*27", "Hatsune Miku"], 159)
            ),
            Some("mv".into())
        );
    }

    #[test]
    fn what_others_put_up_is_left_out() {
        let lemon = song("Lemon", &["米津玄師"], 257);
        let one = |by, secs, badge| {
            pick(&[video("v", "米津玄師 - Lemon", by, secs, badge)], &lemon).is_some()
        };
        assert!(one("Kenshi Yonezu  米津玄師", 275, ARTIST));
        assert!(!one("Kenshi Yonezu  米津玄師", 275, ""));
        assert!(!one("J -KARAOKE", 260, "BADGE_STYLE_TYPE_VERIFIED"));
        assert!(!one("Kenshi Yonezu  米津玄師", 3842, ARTIST));
        assert_eq!(seconds("1:04:02"), Some(3842));
        assert!(!one("Kenshi Yonezu  米津玄師", 60, ARTIST));
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_official_videos() {
        let dir = std::env::temp_dir().join("lunar-clip-test");
        let y = YtmClient::with_storage_dir(dir).unwrap();
        for (title, by, secs) in [
            ("アイドル", "YOASOBI", 214),
            ("唱", "Ado", 193),
            ("Lemon", "米津玄師", 257),
            ("だから僕は音楽を辞めた", "ヨルシカ", 243),
            ("ライラック", "Mrs. GREEN APPLE", 289),
            ("ラビットホール", "DECO*27", 159),
            ("Pretender", "Official髭男dism", 327),
            ("命に嫌われている。", "まふまふ", 275),
            ("水平線", "back number", 289),
        ] {
            let got = y.official_video(&song(title, &[by], secs)).await.unwrap();
            println!(
                "{title}: {:?}",
                got.as_ref().map(|t| (&t.id, t.duration_secs))
            );
            assert!(got.is_some(), "{title}");
        }
    }

    #[test]
    fn a_video_is_told_by_its_picture() {
        let mut t = song("a", &["b"], 1);
        assert!(!is_video(&t));
        t.thumbnail_url = Some("https://i.ytimg.com/vi/abc/hqdefault.jpg".into());
        assert!(is_video(&t));
    }
}
