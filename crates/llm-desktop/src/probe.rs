//! For tests only: does what is written into a file, and writes down where the song is.
use std::io::Write;
use std::rc::Rc;
use std::time::Duration;

use slint::{Timer, TimerMode};

use crate::App;

/// `LUNAR_PROBE` is a folder with `do` for the commands and `log` for the places.
pub fn start(app: &Rc<App>) {
    let Some(dir) = std::env::var_os("LUNAR_PROBE").map(std::path::PathBuf::from) else {
        return;
    };
    let me = app.clone();
    let timer = Box::leak(Box::new(Timer::default()));
    let mut log = std::fs::File::create(dir.join("log")).expect("log");
    timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let file = dir.join("do");
        if let Ok(words) = std::fs::read_to_string(&file) {
            let _ = std::fs::remove_file(&file);
            for line in words.lines() {
                me.probe(line, &dir);
            }
        }
        if let Some(e) = &me.back.engine {
            let s = e.snapshot();
            let id = s.current_track.as_ref().map_or("-", |t| t.id.as_str());
            let q = me.queue.borrow();
            let ids: Vec<&str> = q.items.iter().map(|t| t.id.as_str()).collect();
            let _ = writeln!(
                log,
                "{:.1}\t{id}\t{:.1}\t{:?}\t{}\t{}\t{}\t{}\t{:?}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs_f64()
                    * 1e3,
                s.position_secs * 1e3,
                s.status,
                me.lounge_speed().unwrap_or(0.),
                me.s().get_lounge_here(),
                slint::Model::row_count(&me.s().get_lounge_people()),
                ids.join(","),
                q.current_index,
            );
        }
    });
}

impl App {
    fn probe(self: &Rc<Self>, line: &str, dir: &std::path::Path) {
        let s = self.s();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let n = || rest.parse::<f64>().unwrap_or(0.);
        match word {
            "host" => {
                s.set_lounge_name(rest.into());
                self.open_lounge();
            }
            "invite" => {
                let _ = std::fs::write(dir.join("invite"), self.probe_invite());
            }
            "hidden" => s.set_lounge_hidden(true),
            "name" => s.set_lounge_name(rest.into()),
            "join" => {
                s.set_lounge_paste(rest.into());
                self.join_lounge();
            }
            "yes" => self.answer_guest(true),
            "no" => self.answer_guest(false),
            "toggle" => self.toggle(),
            "next" => self.step_queue(true),
            "seek" => self.seek_to(n()),
            "at" => self.play_at(n() as usize),
            "remove" => self.queue_remove(n() as usize),
            "speed" => self.more("speed"),
            "switch" => self.switch_lounge(n() as i32),
            "leave" => self.end_lounge(),
            "add" | "start" => {
                let songs: Vec<_> = rest
                    .split(',')
                    .map(|id| {
                        crate::js_item_to_track(&serde_json::json!({ "id": id, "title": id }))
                    })
                    .collect();
                if word == "add" {
                    self.lounge_adds(songs, false);
                } else {
                    self.start(songs[0].clone(), None, None);
                }
            }
            _ => eprintln!("probe: {line}"),
        }
        let said = (
            s.get_lounge_note(),
            s.get_toast_title(),
            s.get_lounge_asks(),
        );
        eprintln!("probe {line}: {said:?}");
    }
}
