//! Songs and their music videos: which of the two plays, and when the picture is made.
use std::rc::Rc;
use std::time::Duration;

use llm_core::Track;
use llm_ytm::clip::is_video;
use slint::ComponentHandle;

use crate::{on_ui, App};

/// Up to here a song that was to start as its video still becomes it.
const EARLY: f64 = 8.;

/// Which of the two a song starts as: as it was last chosen for it, else as the settings say.
fn starts_as_video(
    id: &str,
    chosen: Option<&(String, bool)>,
    songs_only: bool,
    first: bool,
) -> bool {
    let own = chosen.filter(|c| c.0 == id).map(|c| c.1);
    !songs_only && own.unwrap_or(first)
}

impl App {
    /// The video of a song: `None` while that is not known, `Some(None)` where it has none.
    fn clip_of(&self, t: &Track) -> Option<Option<Track>> {
        if is_video(t) {
            return Some(Some(t.clone()));
        }
        self.clips.borrow().get(&t.id).cloned()
    }

    fn songs_only(&self) -> bool {
        // In a lounge everyone hears the song itself.
        self.set.borrow().songs_only || self.in_lounge()
    }

    fn as_video(&self, id: &str) -> bool {
        let st = self.set.borrow();
        starts_as_video(
            id,
            self.chosen.borrow().as_ref(),
            st.songs_only,
            st.video_first,
        )
    }

    /// What `t` would be played from.
    pub fn source_of(&self, t: &Track) -> Track {
        let clip = self.clip_of(t).flatten();
        clip.filter(|_| self.as_video(&t.id)).unwrap_or(t.clone())
    }

    /// The id and the length of what is heard, which is the video's where that plays.
    pub fn heard(&self) -> (String, Option<u64>) {
        let id = self.s().get_id().to_string();
        if self.s().get_video_on() {
            if let Some(c) = &*self.clip.borrow() {
                return (c.id.clone(), c.duration_secs);
            }
        }
        let q = self.queue.borrow();
        let secs = q
            .current()
            .filter(|t| t.id == id)
            .and_then(|t| t.duration_secs);
        (id, secs)
    }

    /// Sets everything for a song that begins; says what its sound comes from.
    pub fn clip_begins(self: &Rc<Self>, t: &Track) -> Track {
        self.stop_video();
        let clip = self.clip_of(t).flatten().filter(|_| !self.songs_only());
        let s = self.s();
        s.set_has_video(false);
        // Where it still has to be looked for, the theater does not show the song meanwhile.
        let unknown = self.clip_of(t).is_none() && self.back.ytm.is_some();
        s.set_video_waits(unknown && !self.songs_only() && self.as_video(&t.id));
        s.set_video_there(clip.is_some());
        s.set_video_on(clip.is_some() && self.as_video(&t.id));
        *self.clip.borrow_mut() = clip;
        self.source_of(t)
    }

    /// Loads ahead what comes next.
    pub fn ready(self: &Rc<Self>, next: Option<Track>) {
        let next = if self.settle_queue() {
            self.queue.borrow_mut().peek_next().cloned()
        } else {
            next
        };
        let (Some(e), Some(t)) = (&self.back.engine, next) else {
            return;
        };
        if self.as_video(&t.id) && self.clip_of(&t).is_none() {
            // Which of the two is only known once it was looked for.
            self.look_up(t);
        } else {
            e.prefetch_track(self.source_of(&t).id);
        }
    }

    /// Looks for the video of the song that plays, where that would show.
    pub fn look_for_clip(self: &Rc<Self>) {
        let id = self.s().get_id().to_string();
        if self.songs_only() || !(self.s().get_expanded() || self.as_video(&id)) {
            return;
        }
        let Some(t) = self.current().filter(|t| t.id == id) else {
            return;
        };
        if self.clip_of(&t).is_none() {
            self.look_up(t);
        }
    }

    fn look_up(self: &Rc<Self>, mut t: Track) {
        if self.back.ytm.is_none() || !self.looking.borrow_mut().insert(t.id.clone()) {
            return;
        }
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            // The length says which video fits; a song may only know it once it plays.
            for _ in 0..32 {
                if t.duration_secs.is_some_and(|d| d > 0) {
                    break;
                }
                let now = back.engine.as_ref().map(|e| e.snapshot());
                t.duration_secs = now
                    .filter(|n| n.current_track.as_ref().is_some_and(|c| c.id == t.id))
                    .map(|n| n.duration_secs as u64)
                    .filter(|d| *d > 0);
                if t.duration_secs.is_none() {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            let known = t.duration_secs.is_some();
            let got = match &back.ytm {
                Some(y) if known => y.official_video(&t).await,
                _ => Err("no length".into()),
            };
            on_ui(move |a| {
                a.looking.borrow_mut().remove(&t.id);
                match got {
                    Ok(c) => a.clip_came(&t.id, c),
                    Err(e) => {
                        eprintln!("video of {}: {e}", t.id);
                        if a.s().get_id() == t.id.as_str() && !a.s().get_video_on() {
                            a.s().set_video_waits(false);
                        }
                    }
                }
            });
        });
    }

    fn clip_came(self: &Rc<Self>, id: &str, clip: Option<Track>) {
        self.clips.borrow_mut().insert(id.into(), clip.clone());
        if self.s().get_id() != id {
            let next = self.queue.borrow_mut().peek_next().cloned();
            self.ready(next.filter(|t| t.id == id));
            return;
        }
        if clip.is_none() || self.songs_only() {
            self.s().set_video_waits(false);
            return;
        }
        *self.clip.borrow_mut() = clip;
        self.s().set_video_there(true);
        let early = self
            .back
            .engine
            .as_ref()
            .is_some_and(|e| e.snapshot().position_secs < EARLY);
        if self.as_video(id) && early {
            self.show_as(true);
        } else if !self.s().get_video_on() {
            self.s().set_video_waits(false);
        }
    }

    /// The pointer is on the switch: what it leads to is made ready.
    pub fn video_near(&self) {
        let clip = self.clip.borrow().clone();
        if let (Some(e), Some(c)) = (&self.back.engine, clip) {
            if !self.s().get_video_on() {
                e.prefetch_track(c.id);
            }
        }
    }

    pub fn toggle_video(self: &Rc<Self>) {
        let id = self.s().get_id().to_string();
        if id.is_empty() || self.clip.borrow().is_none() {
            return;
        }
        let on = !self.s().get_video_on();
        *self.chosen.borrow_mut() = Some((id, on));
        self.show_as(on);
    }

    /// Back from the video to the song.
    pub fn leave_video(self: &Rc<Self>) {
        self.show_as(false);
        *self.clip.borrow_mut() = None;
        self.s().set_video_there(false);
    }

    /// From the song to its video or back, at the same place.
    fn show_as(self: &Rc<Self>, on: bool) {
        if self.s().get_video_on() == on {
            return;
        }
        self.s().set_video_on(on);
        let (source, _) = self.heard();
        let clip = self.clip.borrow().clone();
        if let (Some(e), Some(clip), Some(t)) = (&self.back.engine, clip, self.current()) {
            if clip.id != t.id && e.source_id().as_ref() != Some(&source) {
                let (at, paused) = (e.snapshot().position_secs, e.is_paused_intent());
                self.clear_ab("");
                let from = if on { clip } else { t.clone() };
                let end = from
                    .duration_secs
                    .map_or(f64::MAX, |d| (d as f64 - 2.).max(0.));
                self.begins();
                e.play_from(t, from, 0);
                if paused {
                    e.set_paused(true);
                }
                if at > 0.5 {
                    e.seek(at.min(end));
                }
                // The two have words at other times.
                self.lyrics_for_new_song();
            }
        }
        if !on {
            self.no_picture();
        }
        self.picture_due();
        self.watch(30);
    }

    /// The cover again.
    fn no_picture(self: &Rc<Self>) {
        self.stop_video();
        self.s().set_video_waits(false);
        if self.s().get_has_video() {
            self.s().set_has_video(false);
            self.redo_art();
            self.ui.window().request_redraw();
        }
    }

    /// The picture could not be had; the sound goes on.
    pub fn picture_failed(self: &Rc<Self>, turn: u64) {
        let of = |v: &std::cell::RefCell<Option<crate::video::Video>>| {
            v.borrow().as_ref().is_some_and(|v| v.turn == turn)
        };
        if of(&self.next_video) {
            // The one that runs is good enough.
            self.next_video.borrow_mut().take();
            return;
        }
        if !of(&self.video) {
            return;
        }
        self.s().set_video_waits(false);
        if self.s().get_has_video() {
            self.s().set_has_video(false);
            self.redo_art();
        }
        self.notice("映像を読み込めませんでした", true);
    }

    /// Makes the picture while it can be seen, and only then.
    pub fn picture_due(self: &Rc<Self>) {
        let s = self.s();
        let seen = s.get_video_on()
            && s.get_expanded()
            && !s.get_closing()
            && !s.get_mini()
            && !self.hidden.get()
            && !self.covered.get()
            && !self.ui.window().is_minimized();
        let runs = self.video.borrow().is_some();
        if runs && !seen {
            self.stop_video();
        } else if seen && !runs {
            self.connect_card();
            s.set_video_waits(!s.get_has_video());
            self.start_video();
        }
    }

    /// The settings about videos were changed.
    pub fn clip_settings(self: &Rc<Self>) {
        if self.songs_only() {
            self.show_as(false);
            self.s().set_video_there(false);
            *self.clip.borrow_mut() = None;
            return;
        }
        if let Some(t) = self.current() {
            let clip = self.clip_of(&t).flatten();
            self.s().set_video_there(clip.is_some());
            *self.clip.borrow_mut() = clip;
        }
        self.look_for_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::starts_as_video;

    #[test]
    fn what_a_song_starts_as() {
        let chosen = ("a".to_string(), true);
        assert!(!starts_as_video("a", None, false, false));
        assert!(starts_as_video("a", None, false, true));
        assert!(starts_as_video("a", Some(&chosen), false, false));
        // The choice was for that song only.
        assert!(!starts_as_video("b", Some(&chosen), false, false));
        assert!(!starts_as_video("a", Some(&chosen), true, true));
    }
}
