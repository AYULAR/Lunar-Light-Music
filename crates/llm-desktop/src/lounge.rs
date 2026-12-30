//! Lunar Lounge: friends listen to the same place of the same song, each with their own Lunar.
//!
//! The one who invites plays as always; the others follow, and what they press is asked of the
//! one who invited. Nothing of it runs before someone opens a lounge or takes an invitation, and
//! every time there is a new key, so that nobody can be known again by it.
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use llm_core::{PlaybackSnapshot, PlaybackStatus, Track};
use llm_storage::SavedPlaybackState;
use lunar_link::{
    Call, Command, Event, Hello, Link, Options, Peer, PeerId, PlayState, Queue, Room, Shut, Ways,
    Word,
};
use lunar_together::{
    safe_track, Asked, Door, Follow, Invite, Mine, Party, Rights, Sign, Step, Ticket, GOOD_FOR,
    LONGEST, MOST, PURPOSE,
};
use serde::{Deserialize, Serialize};
use slint::{Color, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::phone::news;
use crate::{on_ui, App, Guest};

/// The others reckon where the song is; this much off, in milliseconds, they are told again.
const DRIFT: f64 = 50.;
/// They are told at least this often while something plays.
const OFTEN: f64 = 5000.;
/// How often the one who follows looks where the song is.
const BEAT: Duration = Duration::from_millis(500);
/// So long a broken connection is tried again.
const PATIENCE: Duration = Duration::from_secs(120);

/// What stands behind the letter of each.
const PAINTS: [u32; 8] = [
    0xc9a2ea, 0xf2c08c, 0x8fd0c0, 0xf2a0b8, 0x9dbdf5, 0xc5d98a, 0xe8b0e0, 0xf0a58a,
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The nickname the others see.
    name: String,
    /// Only through the relays, so that nobody learns our IP address.
    hidden: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Role {
    #[default]
    None,
    Host,
    Guest,
}

#[derive(Default)]
pub struct Lounge {
    file: Option<PathBuf>,
    kept: Kept,
    role: Role,
    /// Counts openings and endings, so that late answers are dropped.
    turn: u64,
    link: Option<Link>,

    // The one who invites.
    door: Option<Arc<Door>>,
    /// Gives out the invitation under a code.
    sign: Option<Sign>,
    /// A new code is on its way.
    signing: bool,
    party: Party,
    peers: HashMap<PeerId, Peer>,
    asks: VecDeque<Asked>,
    edition: u64,
    queue: Vec<Track>,
    told: Option<PlayState>,

    // The one who came.
    call: Option<Call>,
    host: Option<Peer>,
    room: Option<Room>,
    state: Option<PlayState>,
    /// The edition of the host's queue that is shown here.
    shown: u64,
    follow: Follow,
    /// What was on before, and comes back afterwards.
    before: Option<SavedPlaybackState>,
    beat: Timer,
}

fn guest(n: u8, name: &str, here: bool, you: bool) -> Guest {
    let paint = PAINTS[n as usize % PAINTS.len()];
    Guest {
        n: n.into(),
        name: name.into(),
        letter: name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
            .into(),
        paint: Color::from_argb_encoded(0xff00_0000 | paint),
        here,
        you,
    }
}

fn ways_of(k: &Kept) -> Ways {
    if k.hidden {
        Ways::Hidden
    } else {
        Ways::Any
    }
}

impl App {
    pub fn in_lounge(&self) -> bool {
        self.lounge.borrow().role != Role::None
    }

    /// Whether what plays here is decided elsewhere.
    pub fn is_guest(&self) -> bool {
        self.lounge.borrow().role == Role::Guest
    }

    pub fn load_lounge(&self, dir: &Path) {
        let file = dir.join("lounge.json");
        let kept = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut l = self.lounge.borrow_mut();
        (l.file, l.kept) = (Some(file), kept);
    }

    // ---- the window to open one or to come to one ----

    pub fn show_lounge_window(self: &Rc<Self>) {
        let s = self.s();
        {
            let l = self.lounge.borrow();
            s.set_lounge_name(l.kept.name.as_str().into());
            s.set_lounge_hidden(l.kept.hidden);
        }
        s.set_lounge_paste("".into());
        s.set_lounge_note("".into());
        s.set_lounge_step("".into());
        self.open_modal("lounge");
    }

    /// An invitation typed or pasted anywhere opens the window with it. Says whether it was one.
    pub fn found_invite(self: &Rc<Self>, words: &str) -> bool {
        if Ticket::found(words).is_none() {
            return false;
        }
        if self.in_lounge() {
            self.toast(
                "もうLunar Loungeに入っています",
                "終わってから、もう一度お試しください",
                "",
            );
            return true;
        }
        self.show_lounge_window();
        self.s().set_lounge_paste(words.trim().into());
        true
    }

    /// The name and the way that were chosen in the window. `None` without a name.
    fn take_choices(&self) -> Option<Kept> {
        let s = self.s();
        let name = s.get_lounge_name().trim().to_string();
        if name.is_empty() {
            s.set_lounge_note("名前を入れてください".into());
            return None;
        }
        let kept = Kept {
            name: lunar_together::shown_name(&name),
            hidden: s.get_lounge_hidden(),
        };
        let mut l = self.lounge.borrow_mut();
        l.kept = kept.clone();
        if let Some(Err(e)) = l
            .file
            .as_ref()
            .map(|f| std::fs::write(f, serde_json::to_vec_pretty(&kept).unwrap_or_default()))
        {
            eprintln!("lounge: {e}");
        }
        Some(kept)
    }

    fn new_turn(&self, role: Role) -> u64 {
        let mut l = self.lounge.borrow_mut();
        l.role = role;
        l.turn += 1;
        l.turn
    }

    fn lounge_failed(self: &Rc<Self>, turn: u64, why: &str) {
        if self.lounge.borrow().turn != turn {
            return;
        }
        self.end_lounge();
        self.s().set_lounge_step("".into());
        self.s().set_lounge_note(why.into());
        if self.s().get_modal() != "lounge" {
            self.toast("Lunar Lounge", why, "");
        }
    }

    /// The window was closed: whoever has not come in yet stops waiting.
    pub fn lounge_window_gone(self: &Rc<Self>) {
        let pending = {
            let l = self.lounge.borrow();
            match l.role {
                Role::None => !self.s().get_lounge_step().is_empty(),
                Role::Host => l.link.is_none(),
                Role::Guest => false,
            }
        };
        if pending {
            self.end_lounge();
        }
    }

    // ---- inviting ----

    pub fn open_lounge(self: &Rc<Self>) {
        if self.in_lounge() {
            return;
        }
        if self.at_phone() {
            return self
                .s()
                .set_lounge_note("スマホで再生中です。このPCに戻してからお試しください".into());
        }
        let Some(kept) = self.take_choices() else {
            return;
        };
        self.s().set_lounge_step("opening".into());
        let turn = self.new_turn(Role::Host);
        let (door, mut asked) = Door::new();
        {
            let mut l = self.lounge.borrow_mut();
            l.party = Party::new(&kept.name);
            l.door = Some(door.clone());
        }
        let rt = self.back.rt.clone();
        rt.spawn(async move {
            let ways = ways_of(&kept);
            let how = Options { key: None, name: kept.name, ways, listen: true };
            let (link, mut heard) = match Link::open(how, door).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("lounge: {e}");
                    return on_ui(move |app| app.lounge_failed(turn, "準備ができませんでした"));
                }
            };
            let sign = Sign::put_up(Invite::new(link.id()), ways);
            let (there, sign) = tokio::join!(link.reachable(Duration::from_secs(12)), sign);
            let sign = match sign {
                Ok(s) if there => s,
                _ => {
                    on_ui(move |app| app.lounge_failed(turn, "インターネットにつながっていません"));
                    return link.close().await;
                }
            };
            on_ui(move |app| app.lounge_ready(turn, link, sign));
            loop {
                tokio::select! {
                    e = heard.recv() => match e {
                        Some(e) => on_ui(move |app| if app.lounge.borrow().turn == turn { app.host_event(e) }),
                        None => return,
                    },
                    Some(a) = asked.recv() => on_ui(move |app| if app.lounge.borrow().turn == turn { app.someone_asks(a) }),
                }
            }
        });
    }

    fn lounge_ready(self: &Rc<Self>, turn: u64, link: Link, sign: Sign) {
        if self.lounge.borrow().turn != turn {
            self.back.rt.spawn(async move { link.close().await });
            return;
        }
        self.lounge.borrow_mut().link = Some(link);
        // The picture of a video runs on another clock than the song.
        self.leave_video();
        self.apply_settings();
        self.s().set_modal("".into());
        self.invites_with(sign);
    }

    /// Puts the code on the clipboard; a new one when the last is no longer good, or when that is
    /// wanted.
    pub fn copy_invite(self: &Rc<Self>, anew: bool) {
        let (turn, link, ways) = {
            let mut l = self.lounge.borrow_mut();
            let (Some(link), Some(door)) = (l.link.clone(), &l.door) else {
                return;
            };
            if l.signing {
                return;
            }
            if !anew && l.sign.is_some() && door.left().is_some() {
                drop(l);
                return self.hand_out();
            }
            (l.sign, l.signing) = (None, true);
            (l.turn, link, ways_of(&l.kept))
        };
        self.show_lounge();
        self.back.rt.spawn(async move {
            let sign = Sign::put_up(Invite::new(link.id()), ways).await;
            on_ui(move |app| {
                if app.lounge.borrow().turn != turn {
                    return;
                }
                app.lounge.borrow_mut().signing = false;
                match sign {
                    Ok(s) => app.invites_with(s),
                    Err(e) => {
                        eprintln!("lounge: {e}");
                        app.show_lounge();
                        app.toast("コードを作れませんでした", "もう一度お試しください", "");
                    }
                }
            });
        });
    }

    /// From now on this code counts.
    fn invites_with(self: &Rc<Self>, sign: Sign) {
        {
            let mut l = self.lounge.borrow_mut();
            if let Some(d) = &l.door {
                d.invite(&sign.invite);
            }
            l.sign = Some(sign);
        }
        self.show_lounge();
        self.hand_out();
        // It is not shown any longer than it is good.
        let me = self.clone();
        Timer::single_shot(GOOD_FOR + Duration::from_secs(1), move || me.show_lounge());
    }

    fn hand_out(self: &Rc<Self>) {
        let (code, words) = match &self.lounge.borrow().sign {
            Some(s) => (s.code.shown(), s.message()),
            None => return,
        };
        self.ui.invoke_copy_text(words.into());
        self.toast(
            &format!("招待コード {code}"),
            "コピーしました。友人に送ってください。1時間使えます",
            "",
        );
    }

    #[cfg(feature = "probe")]
    pub fn probe_invite(&self) -> String {
        let l = self.lounge.borrow();
        l.sign.as_ref().map(Sign::message).unwrap_or_default()
    }

    fn someone_asks(self: &Rc<Self>, a: Asked) {
        self.notify_words("Lunar Lounge", &format!("{}が参加を待っています", a.name));
        self.lounge.borrow_mut().asks.push_back(a);
        self.show_asks();
    }

    fn show_asks(self: &Rc<Self>) {
        let mut l = self.lounge.borrow_mut();
        l.asks.retain(|a| !a.gone());
        let name = l.asks.front().map(|a| a.name.clone());
        self.s().set_lounge_asks(name.unwrap_or_default().into());
    }

    pub fn answer_guest(self: &Rc<Self>, yes: bool) {
        let a = self.lounge.borrow_mut().asks.pop_front();
        if let Some(a) = a {
            if a.gone() {
                self.toast("相手が待つのをやめました", "", "");
            }
            a.answer(yes);
            if !yes {
                // It got into the wrong hands: that invitation is over, and so is its code.
                self.lounge.borrow_mut().sign = None;
                self.show_lounge();
            }
        }
        self.show_asks();
    }

    fn host_event(self: &Rc<Self>, e: Event) {
        match e {
            Event::Joined { peer, name, .. } => {
                let first = {
                    let mut l = self.lounge.borrow_mut();
                    // Everything is told anew, to the others too: it is little.
                    (l.told, l.edition) = (None, l.edition + 1);
                    l.queue.clear();
                    l.peers.insert(peer.id, peer.clone());
                    l.party.came(peer.id, &name)
                };
                if first {
                    self.toast(
                        &format!("{}が参加しました", lunar_together::shown_name(&name)),
                        "Lunar Lounge",
                        "",
                    );
                }
                self.publish();
            }
            Event::Said {
                who,
                word: Word::Ask(c),
            } => self.guest_asks(who, c),
            Event::Lost { who } => {
                let mut l = self.lounge.borrow_mut();
                l.peers.remove(&who);
                l.party.lost(who);
            }
            Event::Left { who } => self.guest_left(who),
            _ => return,
        }
        self.tell_room();
        self.show_lounge();
    }

    fn guest_left(self: &Rc<Self>, who: PeerId) {
        let gone = {
            let mut l = self.lounge.borrow_mut();
            l.peers.remove(&who);
            if let Some(d) = &l.door {
                d.leave(who, false);
            }
            l.party.left(who)
        };
        if let Some(p) = gone {
            self.toast(&format!("{}が退出しました", p.name), "Lunar Lounge", "");
        }
    }

    /// Sends someone away, who cannot come back with this invitation.
    pub fn send_away(self: &Rc<Self>, n: i32) {
        let peer = {
            let mut l = self.lounge.borrow_mut();
            let Some(who) = u8::try_from(n).ok().and_then(|n| l.party.who(n)) else {
                return;
            };
            if let Some(d) = &l.door {
                d.leave(who, true);
            }
            l.party.left(who);
            l.peers.remove(&who)
        };
        if let Some(p) = peer {
            p.leave();
        }
        self.tell_room();
        self.show_lounge();
    }

    fn guest_asks(self: &Rc<Self>, who: PeerId, c: Command) {
        let now = {
            let l = self.lounge.borrow();
            let Some(n) = l.party.number(who).filter(|_| l.party.rights.allows(&c)) else {
                return;
            };
            (
                n,
                (l.queue == self.queue.borrow().items).then_some(l.edition),
            )
        };
        let c = match c {
            Command::Add { tracks, next } => {
                let room = LONGEST.saturating_sub(self.queue.borrow().items.len());
                let tracks: Vec<Track> = tracks
                    .into_iter()
                    .filter_map(safe_track)
                    .take(room)
                    .collect();
                if tracks.is_empty() {
                    return;
                }
                Command::Add { tracks, next }
            }
            c => c,
        };
        let adds = matches!(c, Command::Add { .. });
        if adds {
            self.publish();
        }
        if !self.carry_out(c, now.1) {
            // It went by an old list, and gets the new one.
            self.lounge.borrow_mut().queue.clear();
        }
        if adds {
            self.songs_came(now.0);
        }
        self.lounge.borrow_mut().told = None;
        self.watch(40);
    }

    /// The queue has new songs from this one: puts them in turn, and begins when nothing plays.
    fn songs_came(self: &Rc<Self>, n: u8) {
        let order = {
            let q = self.queue.borrow();
            let mut l = self.lounge.borrow_mut();
            l.party.queue_is(&q.items, n);
            // In shuffle the order says nothing.
            let order = (!q.shuffle)
                .then(|| l.party.round(q.current_index))
                .flatten();
            if let Some(o) = &order {
                l.party.arranged(o);
            }
            order
        };
        if let Some(o) = order {
            let mut q = self.queue.borrow_mut();
            q.items = o.iter().map(|i| q.items[*i].clone()).collect();
        }
        self.queue_changed(None);
        let ended = self
            .back
            .engine
            .as_ref()
            .is_some_and(|e| e.snapshot().status == PlaybackStatus::Ended);
        if self.s().get_id().is_empty() {
            self.play_at(0);
        } else if ended {
            self.step_queue(true);
        }
    }

    /// The switches of the one who invited: 0 to 2 what the others may do, 3 the turns.
    pub fn switch_lounge(self: &Rc<Self>, which: i32) {
        let turns = {
            let mut l = self.lounge.borrow_mut();
            if l.role != Role::Host {
                return;
            }
            let Rights { play, add, arrange } = &mut l.party.rights;
            match which {
                0 => *play ^= true,
                1 => *add ^= true,
                2 => *arrange ^= true,
                _ => l.party.turns ^= true,
            }
            which == 3 && l.party.turns
        };
        if turns {
            self.songs_came(0);
        }
        self.tell_room();
        self.show_lounge();
    }

    fn tell_room(&self) {
        let l = self.lounge.borrow();
        if l.role == Role::Host {
            for (who, p) in &l.peers {
                p.say(&Word::Room(
                    l.party.room(l.party.number(*who).unwrap_or(0), l.edition),
                ));
            }
        }
    }

    /// Called with everything that is published.
    pub fn tell_lounge(&self, snap: &PlaybackSnapshot) {
        if self.lounge.borrow().role != Role::Host {
            return;
        }
        let changed = {
            let q = self.queue.borrow();
            let mut l = self.lounge.borrow_mut();
            let changed = l.queue != q.items || l.edition == 0;
            if changed {
                l.edition += 1;
                l.queue = q.items.clone();
                l.party.queue_is(&q.items, 0);
                let word = Word::Queue(Queue {
                    edition: l.edition,
                    tracks: q.items.clone(),
                    auto: Vec::new(),
                });
                l.peers.values().for_each(|p| {
                    p.say(&word);
                });
            }
            changed
        };
        if changed {
            self.tell_room();
            self.show_adders();
        }
        let mut l = self.lounge.borrow_mut();
        if l.peers.is_empty() {
            return;
        }
        let playing = snap.status == PlaybackStatus::Playing && !snap.waiting_for_network;
        let now = self.play_state(snap, l.edition, playing);
        let late = playing && l.told.as_ref().is_some_and(|t| now.at - t.at > OFTEN);
        if late || news(l.told.as_ref(), &now, DRIFT) {
            let word = Word::State(now.clone());
            l.peers.values().for_each(|p| {
                p.say(&word);
            });
            l.told = Some(now);
        }
    }

    // ---- coming ----

    pub fn join_lounge(self: &Rc<Self>) {
        if self.in_lounge() {
            return;
        }
        let s = self.s();
        let Some(ticket) = Ticket::read(&s.get_lounge_paste()) else {
            return s
                .set_lounge_note("コードが正しくありません。8けたの数字を入れてください".into());
        };
        let Some(kept) = self.take_choices() else {
            return;
        };
        s.set_lounge_note("".into());
        s.set_lounge_step("looking".into());
        let turn = self.new_turn(Role::None);
        self.back.rt.spawn(async move {
            let invite = match ticket.invite(ways_of(&kept)).await {
                Ok(i) => i,
                Err(why) => return on_ui(move |app| app.lounge_failed(turn, why)),
            };
            // Who gave up in the meantime does not knock.
            let (say, still) = tokio::sync::oneshot::channel();
            on_ui(move |app| {
                let still = app.lounge.borrow().turn == turn;
                if still {
                    app.s().set_lounge_step("joining".into());
                }
                let _ = say.send(still);
            });
            if !still.await.unwrap_or(false) {
                return;
            }
            let how = Options {
                key: None,
                name: kept.name.clone(),
                ways: ways_of(&kept),
                listen: false,
            };
            let (link, mut heard) = match Link::open(how, Arc::new(Shut)).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("lounge: {e}");
                    return on_ui(move |app| app.lounge_failed(turn, "準備ができませんでした"));
                }
            };
            let hello = Hello {
                name: kept.name,
                purpose: PURPOSE.into(),
                proof: invite.proof(),
            };
            let call = link.call(invite.host, hello, PATIENCE);
            on_ui(move |app| {
                let mut l = app.lounge.borrow_mut();
                if l.turn == turn {
                    (l.link, l.call) = (Some(link), Some(call));
                } else {
                    app.back.rt.spawn(async move {
                        drop(call);
                        link.close().await
                    });
                }
            });
            while let Some(e) = heard.recv().await {
                on_ui(move |app| {
                    if app.lounge.borrow().turn == turn {
                        app.guest_event(turn, e);
                    }
                });
            }
        });
    }

    fn guest_event(self: &Rc<Self>, turn: u64, e: Event) {
        match e {
            Event::Joined { peer, .. } => {
                let first = self.lounge.borrow().role == Role::None;
                if first {
                    self.come_in();
                }
                self.lounge.borrow_mut().host = Some(peer);
                self.show_lounge();
            }
            Event::Said { word, .. } => self.host_says(word),
            Event::Lost { .. } => {
                {
                    let mut l = self.lounge.borrow_mut();
                    l.host = None;
                    l.follow.let_go();
                }
                self.no_nudge();
                self.show_lounge();
                self.toast("切断されました", "つながり直しています。曲はそのまま流れます", "");
            }
            Event::Left { .. } => {
                self.end_lounge();
                self.toast("Lunar Loungeが終わりました", "前に聴いていた曲に戻しました", "");
            }
            Event::GaveUp { .. } => {
                let was_in = self.is_guest();
                self.lounge_failed(turn, "つながりませんでした。相手のLunarが開いているか確かめてください");
                if was_in {
                    self.toast("切断されました", "前に聴いていた曲に戻しました", "");
                }
            }
            Event::Refused { why, .. } => self.lounge_failed(
                turn,
                match why.as_str() {
                    "full" => "人数がいっぱいです",
                    "old" => "招待の期限が切れています。新しいコードをもらってください",
                    "busy" => "ほかの人の参加を確認しているところです。少し待ってからもう一度お試しください",
                    "invitation" => "このコードはもう使えません。新しいコードをもらってください",
                    _ => "参加できませんでした",
                },
            ),
        }
    }

    /// We were let in: what plays here steps aside.
    fn come_in(self: &Rc<Self>) {
        self.leave_video();
        let before = self.playback_now();
        {
            let mut l = self.lounge.borrow_mut();
            l.role = Role::Guest;
            l.before = before;
            l.follow = Follow::default();
        }
        self.clear_ab("");
        // An answer still on its way is for the queue before.
        self.radio.set(self.radio.get() + 1);
        *self.queue_list.borrow_mut() = None;
        self.pass_anew();
        self.apply_settings();
        self.s().set_modal("".into());
        self.toast(
            "Lunar Loungeに参加しました",
            "音量はこのPCだけで変わります",
            "",
        );
        let me = self.clone();
        self.lounge
            .borrow()
            .beat
            .start(TimerMode::Repeated, BEAT, move || me.follow_host());
    }

    fn host_says(self: &Rc<Self>, w: Word) {
        match w {
            Word::Queue(q) => {
                let tracks: Vec<Track> = q
                    .tracks
                    .into_iter()
                    .take(LONGEST)
                    .map_while(safe_track)
                    .collect();
                {
                    let mut mine = self.queue.borrow_mut();
                    mine.items = tracks;
                    let len = mine.items.len();
                    mine.current_index = mine.current_index.filter(|i| *i < len);
                }
                self.lounge.borrow_mut().shown = q.edition;
                self.queue_changed(None);
            }
            Word::Room(r) => {
                let r = Room {
                    people: r.people.into_iter().take(MOST).collect(),
                    ..r
                };
                self.lounge.borrow_mut().room = Some(r);
                self.show_lounge();
                self.show_adders();
            }
            Word::State(mut st) => {
                st.track = st.track.and_then(safe_track);
                st.speed = if st.speed.is_finite() {
                    st.speed.clamp(0.5, 2.)
                } else {
                    1.
                };
                {
                    let mut q = self.queue.borrow_mut();
                    let id = st.track.as_ref().map(|t| &t.id);
                    let index = st.index.filter(|i| q.items.get(*i).map(|t| &t.id) == id);
                    if index.is_some() {
                        q.current_index = index;
                    }
                    q.set_shuffle(st.shuffle);
                    q.repeat = st.repeat;
                }
                self.s().set_shuffle(st.shuffle);
                self.show_repeat(st.repeat);
                self.lounge.borrow_mut().state = Some(st);
                self.sync_queue();
                self.follow_host();
            }
            _ => {}
        }
    }

    /// Stays at the place where the host is.
    fn follow_host(self: &Rc<Self>) {
        let Some(e) = &self.back.engine else { return };
        if self.seeking.get().is_some() {
            return;
        }
        let snap = e.snapshot();
        let steps = {
            let mut l = self.lounge.borrow_mut();
            let l = &mut *l;
            // While the connection is broken the song goes on by itself.
            let (Some(st), Some(theirs)) = (&l.state, l.host.as_ref().and_then(Peer::their_now))
            else {
                return;
            };
            let mine = Mine {
                id: snap.current_track.as_ref().map(|t| t.id.as_str()),
                playing: !e.is_paused_intent(),
                ready: matches!(
                    snap.status,
                    PlaybackStatus::Playing | PlaybackStatus::Paused | PlaybackStatus::Ended
                ) && !snap.waiting_for_network,
                failed: matches!(snap.status, PlaybackStatus::Error(_)),
                position: snap.position_secs * 1e3,
            };
            l.follow.look(st, mine, lunar_link::now(), theirs)
        };
        for step in steps {
            match step {
                Step::Start {
                    track,
                    position,
                    playing,
                } => {
                    self.fresh_start();
                    self.play(track);
                    if position > 300. {
                        e.seek(position / 1e3);
                    }
                    if !playing {
                        e.set_paused(true);
                    }
                }
                Step::Pause => e.set_paused(true),
                Step::Resume => e.set_paused(false),
                Step::Seek { position } if snap.status == PlaybackStatus::Ended => {
                    self.play_again(position / 1e3)
                }
                Step::Seek { position } => e.seek(position / 1e3),
                Step::Speed { .. } => self.set_dsp(),
                Step::Nudge { to } => {
                    // Nothing to be drawn anew.
                    e.set_nudge(to);
                    continue;
                }
            }
            self.watch(30);
        }
    }

    /// The speed of the one who invited.
    pub fn lounge_speed(&self) -> Option<f32> {
        let l = self.lounge.borrow();
        (l.role == Role::Guest).then(|| l.follow.speed()).flatten()
    }

    /// The speed that was chosen, for those who came.
    pub fn lounge_state_speed(&self) -> Option<f32> {
        let l = self.lounge.borrow();
        l.state
            .as_ref()
            .filter(|_| l.role == Role::Guest)
            .map(|s| s.speed)
    }

    /// Whether the one who invited lets everyone do this. Without a lounge everything is one's own.
    fn may(&self, c: &Command) -> bool {
        let l = self.lounge.borrow();
        l.room.as_ref().is_none_or(|r| {
            Rights {
                play: r.play,
                add: r.add,
                arrange: r.arrange,
            }
            .allows(c)
        })
    }

    /// Whether songs that are added now would arrive.
    pub fn may_add(&self) -> bool {
        let c = Command::Add {
            tracks: vec![],
            next: false,
        };
        self.may(&c) && (!self.is_guest() || self.lounge.borrow().host.is_some())
    }

    /// For one who came: hands what was pressed on to the one who invited. `false` for everyone
    /// else, who does it himself.
    pub fn asks_host(self: &Rc<Self>, c: Command) -> bool {
        if !self.is_guest() {
            return false;
        }
        if !self.may(&c) {
            self.toast(
                "この操作はできません",
                "招待した人の設定で止められています",
                "",
            );
        } else {
            let said = self
                .lounge
                .borrow()
                .host
                .as_ref()
                .is_some_and(|h| h.say(&Word::Ask(c)));
            if !said {
                self.toast("切断されています", "つながり直すのを待っています", "");
            }
        }
        true
    }

    /// The edition of the queue that is shown.
    pub fn shown_edition(&self) -> u64 {
        self.lounge.borrow().shown
    }

    pub fn host_plays(&self) -> bool {
        self.lounge
            .borrow()
            .state
            .as_ref()
            .is_some_and(|s| s.playing)
    }

    /// Adds songs to the queue of everyone. `false` without a lounge.
    pub fn lounge_adds(self: &Rc<Self>, tracks: Vec<Track>, next: bool) -> bool {
        let role = self.lounge.borrow().role;
        match role {
            Role::None => false,
            Role::Guest => self.asks_host(Command::Add { tracks, next }),
            Role::Host => {
                self.publish();
                tracks.iter().for_each(|t| self.was_chosen(&t.id));
                {
                    let mut q = self.queue.borrow_mut();
                    if next {
                        tracks.into_iter().rev().for_each(|t| {
                            q.play_next(t);
                        });
                    } else {
                        q.items.extend(tracks);
                    }
                }
                self.songs_came(0);
                true
            }
        }
    }

    /// Songs were chosen to be played now. The queue belongs to everyone, so it is not thrown
    /// away: they come next. Says whether that was all.
    pub fn lounge_starts(self: &Rc<Self>, mut tracks: Vec<Track>) -> bool {
        tracks.truncate(500);
        let Some(first) = tracks.first().cloned() else {
            return false;
        };
        let words = if tracks.len() == 1 {
            first.title.clone()
        } else {
            format!("{}曲", tracks.len())
        };
        if self.is_guest() {
            let may = self.may_add();
            self.asks_host(Command::Add { tracks, next: true });
            if may {
                self.toast(
                    "次に再生します",
                    &words,
                    first.thumbnail_url.as_deref().unwrap_or(""),
                );
            }
            return true;
        }
        let alone = self.lounge.borrow().party.room(0, 0).people.len() < 2;
        if !self.in_lounge() || alone || self.queue.borrow().items.is_empty() {
            return false;
        }
        self.fresh_start();
        {
            let mut q = self.queue.borrow_mut();
            tracks.into_iter().rev().for_each(|t| {
                q.play_next(t);
            });
        }
        self.publish();
        let at = self.queue.borrow().current_index.map_or(0, |i| i + 1);
        self.play_at(at);
        self.songs_came(0);
        true
    }

    // ---- the end ----

    pub fn end_lounge(self: &Rc<Self>) {
        let old = {
            let mut l = self.lounge.borrow_mut();
            let new = Lounge {
                file: l.file.take(),
                kept: l.kept.clone(),
                turn: l.turn + 1,
                ..Default::default()
            };
            std::mem::replace(&mut *l, new)
        };
        old.beat.stop();
        if let Some(d) = &old.door {
            d.shut();
        }
        if let Some(l) = old.link {
            let call = old.call;
            self.back.rt.spawn(async move {
                // It would call again.
                drop(call);
                l.close().await
            });
        }
        self.show_asks();
        self.show_lounge();
        self.show_adders();
        self.apply_settings();
        self.no_nudge();
        if old.role == Role::Guest {
            match old.before {
                Some(b) => self.bring_back(b),
                None => self.hold(),
            }
        }
    }

    fn no_nudge(&self) {
        if let Some(e) = &self.back.engine {
            e.set_nudge(1.);
        }
    }

    /// Before the program ends, so that the others know at once.
    pub fn leave_lounge(&self) {
        let (link, call) = {
            let mut l = self.lounge.borrow_mut();
            (l.link.take(), l.call.take())
        };
        drop(call);
        if let Some(l) = link {
            let _ = self.back.rt.block_on(async {
                tokio::time::timeout(Duration::from_millis(400), l.close()).await
            });
        }
    }

    /// What is kept for the next start is one's own, not that of the lounge.
    pub fn own_playback(&self) -> Option<Option<SavedPlaybackState>> {
        let l = self.lounge.borrow();
        (l.role == Role::Guest).then(|| l.before.clone())
    }

    // ---- showing ----

    pub fn show_lounge(&self) {
        let s = self.s();
        let (room, role, here) = {
            let l = self.lounge.borrow();
            let room = match l.role {
                Role::Host if l.link.is_some() => Some(l.party.room(0, l.edition)),
                Role::Guest => l.room.clone(),
                _ => None,
            };
            let here = if l.role == Role::Host {
                !l.peers.is_empty()
            } else {
                l.host.is_some()
            };
            (room, l.role, here)
        };
        s.set_lounge(room.is_some());
        s.set_lounge_host(role == Role::Host);
        s.set_lounge_here(here);
        {
            let l = self.lounge.borrow();
            let good = l.door.as_ref().is_some_and(|d| d.left().is_some());
            let code = l.sign.as_ref().filter(|_| good).map(|s| s.code.shown());
            s.set_lounge_code(code.unwrap_or_default().into());
            s.set_lounge_signing(l.signing);
        }
        let people: Vec<Guest> = room
            .iter()
            .flat_map(|r| {
                r.people.iter().map(|p| {
                    guest(
                        p.n,
                        &lunar_together::shown_name(&p.name),
                        p.here && (here || role == Role::Host),
                        p.n == r.you,
                    )
                })
            })
            .collect();
        s.set_lounge_people(ModelRc::new(VecModel::from(people)));
        if let Some(r) = &room {
            s.set_lounge_play(r.play);
            s.set_lounge_add(r.add);
            s.set_lounge_arrange(r.arrange);
            s.set_lounge_turns(r.turns);
        } else {
            s.set_lounge_open(false);
        }
    }

    /// Whose song each of the queue is.
    fn show_adders(&self) {
        let room = {
            let l = self.lounge.borrow();
            match l.role {
                Role::Host => Some(l.party.room(0, l.edition)),
                Role::Guest => l.room.clone(),
                Role::None => None,
            }
        };
        let by: Vec<Guest> = room
            .iter()
            .flat_map(|r| {
                r.by.iter().map(|n| {
                    let p = r.people.iter().find(|p| p.n == *n);
                    p.map_or(
                        Guest {
                            n: -1,
                            ..Default::default()
                        },
                        |p| guest(p.n, &lunar_together::shown_name(&p.name), true, false),
                    )
                })
            })
            .collect();
        self.s().set_lounge_by(ModelRc::new(VecModel::from(by)));
    }

    // ---- whole playlists ----

    pub fn choose_lists(self: &Rc<Self>) {
        self.s().set_lounge_step("".into());
        self.s().set_lounge_note("".into());
        self.lounge_picks
            .set_vec(vec![false; self.side_lists.row_count()]);
        self.count_picks();
        self.open_modal("lounge-lists");
    }

    pub fn pick_lounge_list(&self, i: usize) {
        if let Some(on) = self.lounge_picks.row_data(i) {
            self.lounge_picks.set_row_data(i, !on);
        }
        self.count_picks();
    }

    fn count_picks(&self) {
        self.s()
            .set_lounge_picked(self.lounge_picks.iter().filter(|on| *on).count() as i32);
    }

    pub fn add_lists(self: &Rc<Self>) {
        let ids: Vec<String> = self
            .side_ids()
            .into_iter()
            .zip(self.lounge_picks.iter())
            .filter_map(|(id, on)| on.then_some(id))
            .collect();
        self.s().set_lounge_step("loading".into());
        self.next_list(ids.into(), vec![], self.lounge.borrow().turn);
    }

    /// One after the other, so that they stay in order.
    fn next_list(self: &Rc<Self>, mut ids: VecDeque<String>, mut songs: Vec<Track>, turn: u64) {
        let s = self.s();
        if s.get_modal() != "lounge-lists" || self.lounge.borrow().turn != turn {
            return;
        }
        if let Some(id) = ids.pop_front() {
            return self.fetched("playlist".into(), id, move |app, got| match got {
                Ok(page) => {
                    songs.extend(
                        crate::pages::songs_of(&page)
                            .iter()
                            .map(crate::js_item_to_track),
                    );
                    app.next_list(ids, songs, turn);
                }
                Err(e) => {
                    app.s().set_lounge_step("".into());
                    app.s()
                        .set_lounge_note(format!("読み込めませんでした: {e}").into());
                }
            });
        }
        let mut there: std::collections::HashSet<String> = if s.get_lounge_skip() {
            self.queue
                .borrow()
                .items
                .iter()
                .map(|t| t.id.clone())
                .collect()
        } else {
            Default::default()
        };
        let skip = s.get_lounge_skip();
        songs.retain(|t| !skip || there.insert(t.id.clone()));
        songs.truncate(LONGEST.saturating_sub(self.queue.borrow().items.len()));
        if songs.is_empty() {
            s.set_lounge_step("".into());
            return s.set_lounge_note("新しく足せる曲がありません".into());
        }
        s.set_modal("".into());
        let n = songs.len();
        let may = self.may_add();
        self.lounge_adds(songs, false);
        if may {
            self.toast("キューに追加しました", &format!("{n}曲"), "");
        }
    }

    /// The screens with made-up contents.
    pub fn demo_lounge(self: &Rc<Self>, page: &str) {
        let s = self.s();
        let mut p = Party::new("あお");
        let id = || lunar_link::id_of(&lunar_link::new_key());
        let rio = id();
        for (who, name) in [(id(), "ミナト"), (id(), "ハル"), (rio, "リオ")] {
            p.came(who, name);
        }
        if page != "lounge-all" {
            p.lost(rio);
        }
        let songs = self.queue.borrow().items.clone();
        for (i, n) in [0, 1, 2, 0, 1, 3].into_iter().enumerate() {
            if i < songs.len() {
                let to = if i == 5 { songs.len() } else { i + 1 };
                p.queue_is(&songs[..to], n);
            }
        }
        {
            let mut l = self.lounge.borrow_mut();
            l.role = Role::Guest;
            l.room = Some(p.room(0, 1));
        }
        self.show_lounge();
        self.show_adders();
        s.set_lounge_here(true);
        s.set_lounge_host(true);
        s.set_lounge_code("4827 1935".into());
        let people = s.get_lounge_people();
        for (i, r) in p.room(0, 1).people.iter().enumerate() {
            people.set_row_data(i, guest(r.n, &r.name, r.here, r.n == 0));
        }
        self.lounge.borrow_mut().role = Role::None;
        match page {
            "lounge-start" | "lounge-join" | "lounge-wait" => {
                s.set_lounge(false);
                self.show_lounge_window();
                s.set_lounge_name("あお".into());
                match page {
                    "lounge-join" => s.set_lounge_paste("4827 1935".into()),
                    "lounge-wait" => s.set_lounge_step("joining".into()),
                    _ => {}
                }
            }
            "lounge-ask" => s.set_lounge_asks("ナギ".into()),
            "lounge-lists" => {
                self.choose_lists();
                self.pick_lounge_list(0);
                self.pick_lounge_list(2);
            }
            "lounge-queue" => self.open_panel("queue"),
            "lounge-panel" => {
                // Once the window has its size.
                let me = self.clone();
                Timer::single_shot(Duration::from_secs(1), move || {
                    me.s().invoke_show_lounge(me.win().0 - 492., 50., false)
                });
            }
            _ => {}
        }
    }
}
