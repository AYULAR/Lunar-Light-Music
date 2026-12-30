//! The phone that steers this computer, or takes over what plays here.
//!
//! Nothing of it runs until it is switched on in the settings. Then this computer waits for the
//! phones it has met; whoever else calls is turned away before anything is read. A phone can only
//! do what `lunar_link::Command` holds: play, seek, choose, volume. Files and the login stay here.
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use llm_core::{PlaybackSnapshot, PlaybackStatus, Track};
use lunar_link::{
    Command, Event, Gate, Hello, Link, Options, Peer, PlayState, Queue, Verdict, Word,
};
use lunar_pair::{Code, Keys, GOOD_FOR};
use serde::{Deserialize, Serialize};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode};

use crate::{on_ui, App};

/// So long the other one has to begin with the music.
const HANDED: Duration = Duration::from_secs(20);
/// So long the player has to do what it was asked.
const SETTLED: Duration = Duration::from_millis(120);
/// The phone reckons where the song is by itself; more than this off, it is told again.
const DRIFT: f64 = 400.;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Known {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    on: bool,
    /// The secret key this computer is known by.
    key: String,
    phones: Vec<Known>,
}

impl Store {
    fn load(file: &Path) -> Self {
        std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, file: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let new = file.with_extension("new");
        let _ = std::fs::remove_file(&new);
        let mut how = std::fs::OpenOptions::new();
        how.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        let mut f = how.open(&new)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        f.sync_all()?;
        std::fs::rename(new, file)
    }

    fn key(&mut self) -> [u8; 32] {
        let old = (0..32)
            .map(|i| u8::from_str_radix(self.key.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect::<Option<Vec<u8>>>()
            .and_then(|k| <[u8; 32]>::try_from(k).ok());
        old.unwrap_or_else(|| {
            let key = lunar_link::new_key();
            self.key = key.iter().map(|b| format!("{b:02x}")).collect();
            key
        })
    }

    /// A phone that was met before gets its new name.
    fn meet(&mut self, id: &str, name: &str) {
        let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
        let name = if name.trim().is_empty() {
            "スマホ".into()
        } else {
            name
        };
        match self.phones.iter_mut().find(|p| p.id == id) {
            Some(p) => p.name = name,
            None => self.phones.push(Known {
                id: id.into(),
                name,
            }),
        }
    }
}

/// Lets in the phones that were met.
struct Met(Arc<RwLock<Vec<String>>>);
impl Gate for Met {
    fn admit<'a>(&'a self, who: lunar_link::PeerId, hello: &'a Hello) -> Verdict<'a> {
        let ok = hello.purpose == "remote" && self.0.read().unwrap().contains(&who.to_string());
        Box::pin(async move { ok.then_some(()).ok_or("unknown".into()) })
    }
}

/// Lets in the one who has the code, once.
struct Holder {
    keys: Keys,
    used: AtomicBool,
}
impl Gate for Holder {
    fn admit<'a>(&'a self, _: lunar_link::PeerId, hello: &'a Hello) -> Verdict<'a> {
        let ok = hello.purpose == "pair"
            && self.keys.proven_by(&hello.proof)
            && !self.used.swap(true, Ordering::AcqRel);
        Box::pin(async move { ok.then_some(()).ok_or("code".into()) })
    }
}

#[derive(Default)]
pub struct Phone {
    file: Option<PathBuf>,
    store: Store,
    met: Arc<RwLock<Vec<String>>>,
    link: Option<Link>,
    /// Counts starts and stops, so that late answers are dropped.
    turn: u64,
    peer: Option<Peer>,
    /// The music goes on at the phone.
    away: bool,
    /// Asked the phone to take or to give, at this time.
    asked: Option<Instant>,
    /// The phone's music is beginning here: its song, and since when.
    taking: Option<(String, Instant)>,
    edition: u64,
    queue: Vec<Track>,
    told: Option<PlayState>,
    /// Nothing is told before this time.
    quiet: Option<Instant>,
    quiet_timer: Timer,
    pairing: Option<Link>,
    pair_turn: u64,
    pair_timer: Timer,
    wait_timer: Timer,
}

fn computer_name() -> String {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    } else {
        std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
    };
    name.map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && n != "localhost")
        .unwrap_or("デスクトップPC".into())
}

/// The picture of a text, one pixel for each square, with the white edge it needs.
fn picture(text: &str) -> Image {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M) else {
        return Image::default();
    };
    let (n, edge) = (code.width(), 1);
    let wide = n + 2 * edge;
    let mut px = SharedPixelBuffer::<Rgb8Pixel>::new(wide as u32, wide as u32);
    px.make_mut_slice().fill(Rgb8Pixel::new(255, 255, 255));
    for (i, c) in code.to_colors().into_iter().enumerate() {
        if c == qrcode::Color::Dark {
            px.make_mut_slice()[(i / n + edge) * wide + i % n + edge] = Rgb8Pixel::new(20, 16, 29);
        }
    }
    Image::from_rgb8(px)
}

fn left_words(left: Duration) -> String {
    let s = left.as_secs();
    format!("あと {}:{:02} 使えます", s / 60, s % 60)
}

/// Whether the phone has to be told: something changed, or the song is not where it reckons.
pub fn news(told: Option<&PlayState>, now: &PlayState, drift: f64) -> bool {
    told.is_none_or(|t| {
        let same = PlayState {
            position: t.position,
            at: t.at,
            ..now.clone()
        } == *t;
        !same || (t.position_at(now.at) - now.position).abs() > drift
    })
}

impl App {
    /// At the start: goes on waiting for the phone if that was switched on.
    pub fn start_phone(self: &Rc<Self>, dir: &Path) {
        {
            let mut p = self.phone.borrow_mut();
            let file = dir.join("phones.json");
            p.store = Store::load(&file);
            p.file = Some(file);
        }
        if self.phone.borrow().store.on {
            self.open_link();
        }
        self.show_phone();
    }

    fn keep_phones(&self) {
        let p = self.phone.borrow();
        *p.met.write().unwrap() = p.store.phones.iter().map(|k| k.id.clone()).collect();
        if let Some(Err(e)) = p.file.as_ref().map(|f| p.store.save(f)) {
            eprintln!("phones: {e}");
        }
    }

    /// Brings the page of the settings and the player up to date.
    fn show_phone(&self) {
        let s = self.s();
        {
            let p = self.phone.borrow();
            let here = p.peer.as_ref().map(|p| p.id.to_string());
            s.set_phone_there(here.is_some());
            s.set_at_phone(p.away && here.is_some());
            s.set_where_waits(p.asked.is_some());
            if let Some(k) = p.store.phones.iter().find(|k| Some(&k.id) == here.as_ref()) {
                s.set_phone_name(k.name.as_str().into());
            }
            let mut a = self.around.borrow_mut();
            a.phone_on = p.store.on;
            a.phones = p
                .store
                .phones
                .iter()
                .map(|k| (k.name.clone(), Some(&k.id) == here.as_ref()))
                .collect();
        }
        if !s.get_phone_there() {
            s.set_where_open(false);
        }
        if self.settings_open() {
            self.sync_settings();
        }
    }

    // ---- waiting for the phone ----

    pub fn switch_phone(self: &Rc<Self>) {
        let on = {
            let mut p = self.phone.borrow_mut();
            p.store.on ^= true;
            p.store.on
        };
        self.keep_phones();
        if on {
            self.open_link();
        } else {
            self.close_link();
        }
        self.show_phone();
    }

    fn open_link(self: &Rc<Self>) {
        let (key, turn, met) = {
            let mut p = self.phone.borrow_mut();
            if p.link.is_some() {
                return;
            }
            p.turn += 1;
            (p.store.key(), p.turn, p.met.clone())
        };
        self.keep_phones();
        self.back.rt.spawn(async move {
            let how = || Options {
                key: Some(key),
                name: computer_name(),
                listen: true,
                ..Default::default()
            };
            let (link, mut heard) = loop {
                match Link::open(how(), Arc::new(Met(met.clone()))).await {
                    Ok(l) => break l,
                    Err(e) => eprintln!("phone: {e}"),
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            };
            on_ui(move |app| {
                let mut p = app.phone.borrow_mut();
                if p.turn == turn {
                    p.link = Some(link);
                } else {
                    app.back.rt.spawn(async move { link.close().await });
                }
            });
            while let Some(e) = heard.recv().await {
                on_ui(move |app| {
                    if app.phone.borrow().turn == turn {
                        app.phone_event(e);
                    }
                });
            }
        });
    }

    fn close_link(&self) {
        let link = {
            let mut p = self.phone.borrow_mut();
            p.turn += 1;
            (p.peer, p.away, p.asked, p.taking, p.told) = (None, false, None, None, None);
            p.link.take()
        };
        if let Some(l) = link {
            self.back.rt.spawn(async move { l.close().await });
        }
    }

    /// Before the program ends, so that the phone knows at once.
    pub fn leave_phone(&self) {
        let link = self.phone.borrow_mut().link.take();
        if let Some(l) = link {
            let _ = self.back.rt.block_on(async {
                tokio::time::timeout(Duration::from_millis(400), l.close()).await
            });
        }
    }

    fn phone_event(self: &Rc<Self>, e: Event) {
        match e {
            Event::Joined { peer, name, .. } => {
                {
                    let mut p = self.phone.borrow_mut();
                    // The one who came last is the one in the hand.
                    if let Some(old) = p.peer.replace(peer.clone()).filter(|o| o.id != peer.id) {
                        old.leave();
                    }
                    p.store.meet(&peer.id.to_string(), &name);
                    (p.told, p.queue, p.away, p.asked, p.taking) =
                        (None, vec![], false, None, None);
                }
                self.keep_phones();
                self.publish();
            }
            Event::Said { who, word } => {
                if self
                    .phone
                    .borrow()
                    .peer
                    .as_ref()
                    .is_some_and(|p| p.id == who)
                {
                    self.phone_word(word);
                }
            }
            Event::Lost { who } | Event::Left { who } => {
                let broke = matches!(e, Event::Lost { .. });
                {
                    let mut p = self.phone.borrow_mut();
                    if p.peer.as_ref().is_none_or(|p| p.id != who) {
                        return;
                    }
                    (p.peer, p.away, p.asked, p.taking, p.told) = (None, false, None, None, None);
                }
                if broke && self.playing_here() {
                    self.toast("スマホが離れました", "再生は続きます", "");
                }
                self.watch(1);
            }
            Event::Refused { .. } | Event::GaveUp { .. } => {}
        }
        self.show_phone();
    }

    fn playing_here(&self) -> bool {
        self.back
            .engine
            .as_ref()
            .is_some_and(|e| e.snapshot().status == PlaybackStatus::Playing)
    }

    fn say(&self, w: Word) -> bool {
        self.phone.borrow().peer.as_ref().is_some_and(|p| p.say(&w))
    }

    fn phone_word(self: &Rc<Self>, w: Word) {
        match w {
            Word::Ask(c) => self.phone_asks(c),
            Word::Give { .. } if self.in_lounge() => {
                self.say(Word::Taken { ok: false });
            }
            Word::Give { queue, state } => self.take(queue, state),
            Word::Taken { ok } => {
                if self.phone.borrow_mut().asked.take().is_none() {
                    // Too late: it goes on here.
                    self.say(Word::Ask(Command::Pause));
                    return;
                }
                if ok {
                    self.hold();
                    self.phone.borrow_mut().away = true;
                } else {
                    self.toast(
                        "スマホに切り替えられませんでした",
                        "このPCで再生を続けます",
                        "",
                    );
                }
            }
            Word::State(st) => {
                let here = self.playing_here();
                let mut p = self.phone.borrow_mut();
                // Joined again while it goes on there.
                p.away =
                    st.track.is_some() && (p.away || st.playing) && !here && p.taking.is_none();
                drop(p);
                self.watch(1);
            }
            _ => {}
        }
        self.show_phone();
    }

    /// What was seen in another edition of the queue may be another song by now.
    fn phone_asks(self: &Rc<Self>, c: Command) {
        let now = {
            let p = self.phone.borrow();
            (p.queue == self.queue.borrow().items).then_some(p.edition)
        };
        if c == Command::Fetch {
            self.give();
        } else if !self.carry_out(c, now) {
            // It goes by an old list, and gets the new one.
            self.phone.borrow_mut().queue.clear();
        }
        self.phone.borrow_mut().told = None;
        self.settle();
    }

    /// Does what someone else asked for. `now` is the edition of the queue as it is. `false` when
    /// it was meant for another one.
    pub fn carry_out(self: &Rc<Self>, c: Command, now: Option<u64>) -> bool {
        let s = self.s();
        match c {
            Command::Play => self.set_playing(true),
            Command::Pause => self.set_playing(false),
            Command::Next => self.step_queue(true),
            Command::Previous => s.invoke_prev(),
            Command::Seek { position } if position.is_finite() => {
                self.seek_to(position.max(0.) / 1e3)
            }
            Command::Volume { to } if to.is_finite() => self.set_volume(to.clamp(0., 1.)),
            Command::Speed { to } if self.is_guest() => {
                self.asks_host(Command::Speed { to });
            }
            Command::Speed { to } if to.is_finite() => {
                self.change(|s| s.playback_speed = to.clamp(0.5, 2.))
            }
            Command::Shuffle { on } if on != self.queue.borrow().shuffle => {
                s.invoke_toggle_shuffle()
            }
            Command::Repeat { mode } => {
                if self.asks_host(Command::Repeat { mode }) {
                    return true;
                }
                self.queue.borrow_mut().repeat = mode;
                self.show_repeat(mode);
                self.queue_changed(None);
            }
            Command::PlayAt { index, edition } if Some(edition) == now => self.play_at(index),
            Command::Add { tracks, next } => {
                if self.is_guest() {
                    return self.asks_host(Command::Add { tracks, next });
                }
                {
                    let mut q = self.queue.borrow_mut();
                    if next {
                        tracks.into_iter().rev().for_each(|t| {
                            q.play_next(t);
                        });
                    } else {
                        tracks.into_iter().for_each(|t| {
                            q.enqueue_end(t);
                        });
                    }
                }
                self.queue_changed(None);
            }
            Command::Move { from, to, edition } if Some(edition) == now => {
                self.queue_move(from, to)
            }
            Command::Remove { index, edition } if Some(edition) == now => self.queue_remove(index),
            _ => return false,
        }
        true
    }

    // ---- telling ----

    /// The player needs a moment to do what it was asked. Until then the phone would hear of the old state.
    fn settle(self: &Rc<Self>) {
        let me = self.clone();
        let mut p = self.phone.borrow_mut();
        p.quiet = Some(Instant::now() + SETTLED);
        p.quiet_timer
            .start(TimerMode::SingleShot, SETTLED, move || {
                me.phone.borrow_mut().quiet = None;
                me.publish();
            });
    }

    /// What plays, as others are told.
    pub fn play_state(&self, snap: &PlaybackSnapshot, edition: u64, playing: bool) -> PlayState {
        let q = self.queue.borrow();
        let mut track = snap.current_track.clone().or_else(|| q.current().cloned());
        if let Some(t) = track
            .as_mut()
            .filter(|t| t.duration_secs.is_none() && snap.duration_secs > 0.)
        {
            t.duration_secs = Some(snap.duration_secs.round() as _);
        }
        // At a change of songs the queue is a moment ahead of the player.
        let id = track.as_ref().map(|t| t.id.as_str());
        let at = |i: &usize| q.items.get(*i).map(|t| t.id.as_str()) == id;
        let index = q
            .current_index
            .filter(at)
            .or_else(|| (0..q.items.len()).find(at));
        PlayState {
            index: index.or(q.current_index),
            track,
            playing,
            position: snap.position_secs.max(0.) * 1e3,
            at: lunar_link::now(),
            speed: self.set.borrow().playback_speed,
            volume: self.s().get_volume(),
            shuffle: q.shuffle,
            repeat: q.repeat,
            edition,
        }
    }

    /// Called with everything that is published.
    pub fn tell_phone(&self, snap: &PlaybackSnapshot) {
        let mut p = self.phone.borrow_mut();
        let Some(peer) = p.peer.clone() else { return };
        if p.away || p.quiet.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let q = self.queue.borrow();
        if p.queue != q.items || p.edition == 0 {
            p.edition += 1;
            p.queue = q.items.clone();
            let auto = self.auto_in(&q.items);
            peer.say(&Word::Queue(Queue {
                edition: p.edition,
                tracks: q.items.clone(),
                auto,
            }));
        }
        drop(q);
        let now = self.play_state(snap, p.edition, self.s().get_playing());
        if news(p.told.as_ref(), &now, DRIFT) && peer.say(&Word::State(now.clone())) {
            p.told = Some(now);
        }
    }

    /// Called whenever the player was looked at.
    pub fn look_for_phone(self: &Rc<Self>, snap: &PlaybackSnapshot) {
        let playing = snap.status == PlaybackStatus::Playing;
        let mut p = self.phone.borrow_mut();
        if let Some((id, since)) = &p.taking {
            let mine = snap.current_track.as_ref().is_some_and(|t| t.id == *id);
            let failed =
                matches!(snap.status, PlaybackStatus::Error(_)) || since.elapsed() > HANDED;
            if playing && mine || failed {
                p.taking = None;
                p.asked = None;
                p.away = !playing;
                p.told = None;
                drop(p);
                if !playing {
                    self.hold();
                    self.toast("このPCで再生できませんでした", "スマホで再生を続けます", "");
                }
                self.say(Word::Taken { ok: playing });
                self.publish();
                self.show_phone();
            }
        } else if playing && p.away {
            // Someone started a song here: only one of the two is heard.
            p.away = false;
            p.told = None;
            drop(p);
            self.say(Word::Ask(Command::Pause));
            self.publish();
            self.show_phone();
        }
    }

    pub fn at_phone(&self) -> bool {
        self.phone.borrow().away
    }

    // ---- from one to the other ----

    /// Goes on with the music at the phone, or here.
    pub fn where_to(self: &Rc<Self>, phone: bool) {
        if self.in_lounge() {
            return self.toast("Lunar Loungeの間は切り替えられません", "", "");
        }
        {
            let p = self.phone.borrow();
            if p.peer.is_none() || p.asked.is_some() || p.taking.is_some() || p.away == phone {
                return;
            }
        }
        if phone {
            if self.s().get_id().is_empty() {
                return;
            }
            self.give();
        } else if !self.say(Word::Ask(Command::Fetch)) {
            return;
        }
        self.phone.borrow_mut().asked = Some(Instant::now());
        self.show_phone();
        let me = self.clone();
        self.phone
            .borrow()
            .wait_timer
            .start(TimerMode::SingleShot, HANDED, move || {
                let late = {
                    let mut p = me.phone.borrow_mut();
                    p.taking.is_none() && p.asked.take().is_some()
                };
                if late {
                    me.toast(
                        "切り替えられませんでした",
                        "スマホの画面を開いて、もう一度お試しください",
                        "",
                    );
                    me.show_phone();
                }
            });
    }

    /// Sends the whole queue. It goes on here until the phone says that it is heard there.
    fn give(self: &Rc<Self>) {
        let Some(engine) = &self.back.engine else {
            return;
        };
        let snap = engine.snapshot();
        let tracks = self.queue.borrow().items.clone();
        let auto = self.auto_in(&tracks);
        let edition = {
            let mut p = self.phone.borrow_mut();
            p.edition += 1;
            p.queue = tracks.clone();
            p.told = None;
            p.quiet = None;
            p.edition
        };
        let state = self.play_state(&snap, edition, self.s().get_playing());
        if state.track.is_none() && tracks.is_empty() {
            return;
        }
        let word = Word::Give {
            queue: Queue {
                edition,
                tracks,
                auto,
            },
            state,
        };
        if self.say(word) {
            // The phone may have asked for it itself.
            self.phone.borrow_mut().asked = Some(Instant::now());
        }
    }

    fn take(self: &Rc<Self>, queue: Queue, st: PlayState) {
        let Some(track) = st
            .index
            .and_then(|i| queue.tracks.get(i))
            .cloned()
            .or(st.track.clone())
        else {
            self.say(Word::Taken { ok: false });
            return;
        };
        let their = self
            .phone
            .borrow()
            .peer
            .as_ref()
            .and_then(|p| p.their_now());
        let at = their.map_or(st.position, |t| st.position_at(t)) / 1e3;
        // The same song goes on without a break: only what is around it changes.
        let same = !self.phone.borrow().away
            && self.playing_here() == st.playing
            && self.back.engine.as_ref().is_some_and(|e| {
                let snap = e.snapshot();
                snap.current_track
                    .as_ref()
                    .is_some_and(|t| t.id == track.id)
                    && (snap.position_secs - at).abs() < 4.
            });
        if !same {
            self.fresh_start();
            self.pass_anew();
        }
        // An answer still on its way is for another queue.
        self.radio.set(self.radio.get() + 1);
        *self.queue_list.borrow_mut() = None;
        {
            let mut pass = self.pass.borrow_mut();
            pass.auto.clear();
            pass.auto.extend(queue.auto);
        }
        {
            let mut q = self.queue.borrow_mut();
            q.current_index = st.index.filter(|i| *i < queue.tracks.len()).or(Some(0));
            q.items = if queue.tracks.is_empty() {
                vec![track.clone()]
            } else {
                queue.tracks
            };
            q.set_shuffle(st.shuffle);
            q.repeat = st.repeat;
        }
        self.settle_queue();
        self.s().set_shuffle(st.shuffle);
        self.show_repeat(st.repeat);
        if same {
            self.queue_changed(None);
            self.say(Word::Taken { ok: true });
            return self.publish();
        }
        {
            let mut p = self.phone.borrow_mut();
            p.taking = st.playing.then(|| (track.id.clone(), Instant::now()));
            p.away = false;
            p.told = None;
            if !st.playing {
                p.asked = None;
            }
        }
        self.play(track);
        if let Some(e) = &self.back.engine {
            if at > 1. {
                e.seek(at);
            }
            if !st.playing {
                e.set_paused(true);
                self.say(Word::Taken { ok: true });
                self.show_phone();
            }
        }
        self.settle();
        self.publish();
    }

    // ---- meeting ----

    pub fn meet_phone(self: &Rc<Self>) {
        let turn = {
            let mut p = self.phone.borrow_mut();
            p.pair_turn += 1;
            p.store.on = true;
            p.pair_turn
        };
        self.open_link();
        self.show_phone();
        self.s().set_pair_step("wait".into());
        if self.s().get_modal() != "pair" {
            self.open_modal("pair");
        }
        self.back.rt.spawn(async move {
            let Ok((code, keys)) = tokio::task::spawn_blocking(|| {
                let code = Code::new();
                let keys = code.keys();
                (code, keys)
            })
            .await
            else {
                return;
            };
            let how = Options {
                key: Some(keys.key),
                name: computer_name(),
                listen: true,
                ..Default::default()
            };
            let (link, mut heard) = match Link::open(
                how,
                Arc::new(Holder {
                    keys,
                    used: AtomicBool::new(false),
                }),
            )
            .await
            {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("phone: {e}");
                    return on_ui(move |app| app.pair_failed(turn, "つなぐ準備ができませんでした"));
                }
            };
            if !link.reachable(Duration::from_secs(12)).await {
                on_ui(move |app| app.pair_failed(turn, "インターネットにつながっていません"));
                return link.close().await;
            }
            // Not kept here: the events only end once nobody holds the link.
            on_ui(move |app| app.pair_ready(turn, link, code));
            while let Some(e) = heard.recv().await {
                if let Event::Joined { peer, name, .. } = e {
                    on_ui(move |app| app.pair_done(turn, peer, &name));
                }
            }
        });
    }

    fn pair_ready(self: &Rc<Self>, turn: u64, link: Link, code: Code) {
        if self.phone.borrow().pair_turn != turn {
            self.back.rt.spawn(async move { link.close().await });
            return;
        }
        let s = self.s();
        s.set_pair_code(code.shown().into());
        s.set_pair_picture(picture(&code.link()));
        s.set_pair_left(left_words(GOOD_FOR).into());
        s.set_pair_step("show".into());
        let (me, since) = (self.clone(), Instant::now());
        let mut p = self.phone.borrow_mut();
        p.pairing = Some(link);
        p.pair_timer.start(
            TimerMode::Repeated,
            Duration::from_secs(1),
            move || match GOOD_FOR.checked_sub(since.elapsed()) {
                Some(left) => me.s().set_pair_left(left_words(left).into()),
                None => me.pair_failed(turn, "コードの時間が切れました"),
            },
        );
    }

    fn pair_failed(self: &Rc<Self>, turn: u64, why: &str) {
        if self.phone.borrow().pair_turn != turn {
            return;
        }
        self.end_pairing();
        self.s().set_pair_note(why.into());
        self.s().set_pair_step("fail".into());
    }

    fn pair_done(self: &Rc<Self>, turn: u64, peer: Peer, name: &str) {
        let mine = self
            .phone
            .borrow()
            .link
            .as_ref()
            .map(|l| l.id().to_string());
        let Some(id) = mine.filter(|_| self.phone.borrow().pair_turn == turn) else {
            return peer.leave();
        };
        self.phone
            .borrow_mut()
            .store
            .meet(&peer.id.to_string(), name);
        self.keep_phones();
        peer.say(&Word::Meet { id });
        self.s().set_phone_name(name.into());
        self.s().set_pair_step("done".into());
        // The phone reads who we are, and then calls the lasting key.
        let link = self.phone.borrow_mut().pairing.take();
        self.end_pairing();
        self.back.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if let Some(l) = link {
                l.close().await;
            }
        });
        self.show_phone();
    }

    /// The window was closed, or the code is used up.
    pub fn end_pairing(&self) {
        let link = {
            let mut p = self.phone.borrow_mut();
            p.pair_turn += 1;
            p.pair_timer.stop();
            p.pairing.take()
        };
        self.s().set_pair_code("".into());
        self.s().set_pair_picture(Image::default());
        if let Some(l) = link {
            self.back.rt.spawn(async move { l.close().await });
        }
    }

    pub fn forget_phone(self: &Rc<Self>, n: usize) {
        let gone = {
            let mut p = self.phone.borrow_mut();
            if n >= p.store.phones.len() {
                return;
            }
            let k = p.store.phones.remove(n);
            let here = p.peer.as_ref().is_some_and(|p| p.id.to_string() == k.id);
            if here {
                (p.away, p.asked, p.taking, p.told) = (false, None, None, None);
            }
            here.then(|| p.peer.take()).flatten()
        };
        self.keep_phones();
        if let Some(p) = gone {
            p.leave();
        }
        self.show_phone();
    }

    /// The screens with made-up contents.
    pub fn demo_phone(self: &Rc<Self>, page: &str) {
        let s = self.s();
        s.set_phone_name("Xperia 10 IV".into());
        match page {
            "phone" | "phone-away" => {
                s.set_phone_there(true);
                s.set_at_phone(page == "phone-away");
            }
            "pair" | "pair-done" | "pair-fail" => {
                self.go_name("settings");
                let code = Code::read("K7MWPR4T").expect("a code");
                s.set_pair_code(code.shown().into());
                s.set_pair_picture(picture(&code.link()));
                s.set_pair_left(left_words(Duration::from_secs(102)).into());
                s.set_pair_note("コードの時間が切れました".into());
                s.set_pair_step(page.strip_prefix("pair-").unwrap_or("show").into());
                self.open_modal("pair");
            }
            _ => {
                {
                    let mut a = self.around.borrow_mut();
                    (a.phone_on, a.phones) = (true, vec![("Xperia 10 IV".into(), true)]);
                }
                self.go_name("settings");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(position: f64, at: f64) -> PlayState {
        PlayState {
            track: None,
            playing: true,
            position,
            at,
            speed: 1.,
            volume: 0.5,
            shuffle: false,
            repeat: Default::default(),
            index: Some(0),
            edition: 1,
        }
    }

    #[test]
    fn the_phone_is_only_told_what_it_cannot_reckon() {
        let told = state(1000., 0.);
        let news = |told: Option<&PlayState>, now: &PlayState| news(told, now, DRIFT);
        assert!(news(None, &told));
        assert!(!news(Some(&told), &state(6000., 5000.)));
        assert!(!news(Some(&told), &state(6300., 5000.)));
        assert!(news(Some(&told), &state(9000., 5000.)), "moved");
        assert!(news(
            Some(&told),
            &PlayState {
                volume: 0.6,
                ..state(6000., 5000.)
            }
        ));
        assert!(news(
            Some(&told),
            &PlayState {
                playing: false,
                ..state(6000., 5000.)
            }
        ));
    }

    #[test]
    fn phones_and_the_key_are_kept() {
        let file = std::env::temp_dir().join(format!("lunar-phones-{}.json", std::process::id()));
        let mut s = Store {
            on: true,
            ..Default::default()
        };
        let key = s.key();
        assert_eq!(key, s.key(), "the key stays");
        s.meet("a", "Xperia\n");
        s.meet("b", "  ");
        s.meet("a", "Xperia 10 IV");
        assert_eq!(
            s.phones.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["Xperia 10 IV", "スマホ"]
        );
        s.save(&file).unwrap();
        s.save(&file).unwrap();
        assert_eq!(Store::load(&file), s);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::write(&file, "broken").unwrap();
        assert_eq!(Store::load(&file), Store::default());
        std::fs::remove_file(&file).unwrap();
    }

    #[tokio::test]
    async fn only_a_phone_that_was_met_comes_in() {
        let who = Link::open(
            Options {
                ways: lunar_link::Ways::Near,
                ..Default::default()
            },
            Arc::new(lunar_link::Shut),
        )
        .await
        .unwrap()
        .0
        .id();
        let gate = Met(Arc::new(RwLock::new(vec![])));
        let hello = |purpose: &str| Hello {
            name: "x".into(),
            purpose: purpose.into(),
            proof: String::new(),
        };
        assert!(gate.admit(who, &hello("remote")).await.is_err());
        gate.0.write().unwrap().push(who.to_string());
        assert!(gate.admit(who, &hello("remote")).await.is_ok());
        assert!(gate.admit(who, &hello("together")).await.is_err());
    }

    #[tokio::test]
    async fn a_code_lets_in_one_phone_once() {
        let who = Link::open(
            Options {
                ways: lunar_link::Ways::Near,
                ..Default::default()
            },
            Arc::new(lunar_link::Shut),
        )
        .await
        .unwrap()
        .0
        .id();
        let keys = Code::new().keys();
        let gate = Holder {
            keys: keys.clone(),
            used: AtomicBool::new(false),
        };
        let hello = |proof: &str| Hello {
            name: "x".into(),
            purpose: "pair".into(),
            proof: proof.into(),
        };
        assert!(gate.admit(who, &hello("wrong")).await.is_err());
        assert!(gate.admit(who, &hello(&keys.proof)).await.is_ok());
        assert!(gate.admit(who, &hello(&keys.proof)).await.is_err());
    }
}
