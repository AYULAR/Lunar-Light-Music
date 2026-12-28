//! Signing in inside the app: the window is a small program of its own (`lunar-login`, next to
//! this one), which hands over the cookies through a pipe and is gone afterwards.
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;

use crate::login::From;
use crate::{on_ui, App};

pub struct Window {
    child: Child,
    turn: u64,
}

impl Window {
    fn ask(&mut self, what: &str) -> bool {
        self.child
            .stdin
            .as_mut()
            .is_some_and(|i| writeln!(i, "{what}").is_ok())
    }
}

/// What the window says.
#[derive(Debug, PartialEq)]
enum Said {
    Cookies(String),
    Missing(String),
    Failed(String),
}

fn listen(from: impl BufRead, mut hear: impl FnMut(Said)) {
    let mut jar: Option<String> = None;
    for l in from.lines().map_while(Result::ok) {
        if let Some(j) = &mut jar {
            if l == "end" {
                hear(Said::Cookies(jar.take().unwrap()));
            } else {
                j.push_str(&l);
                j.push('\n');
            }
        } else if l == "cookies" {
            jar = Some(String::new());
        } else if let Some(w) = l.strip_prefix("missing ") {
            hear(Said::Missing(w.into()));
        } else if let Some(w) = l.strip_prefix("failed ") {
            hear(Said::Failed(w.into()));
        }
    }
}

fn program() -> Option<PathBuf> {
    let p = std::env::current_exe()
        .ok()?
        .with_file_name(format!("lunar-login{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

impl App {
    pub fn open_login(self: &Rc<Self>) {
        if self
            .login_window
            .borrow_mut()
            .as_mut()
            .is_some_and(|w| w.ask("show"))
        {
            return;
        }
        let Some(profile) = &self.back.login_profile else {
            return;
        };
        if self.back.client().is_none() {
            // Left over from an account that was logged out.
            let _ = std::fs::remove_dir_all(profile);
        }
        let made = std::fs::create_dir_all(profile).map_err(|e| e.to_string());
        #[cfg(unix)]
        let _ =
            std::fs::set_permissions(profile, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let child = made
            .and_then(|_| {
                program().ok_or("ログイン用のプログラム (lunar-login) が見つかりません".to_string())
            })
            .and_then(|p| {
                Command::new(p)
                    .arg(profile)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(|e| e.to_string())
            });
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return self.say_login(format!("エラー: {e}")),
        };
        let out = child.stdout.take().expect("asked for above");
        let turn = self.window_turn.get() + 1;
        self.window_turn.set(turn);
        *self.login_window.borrow_mut() = Some(Window { child, turn });
        self.say_login(
            "ログイン完了後に自動で同期されます（手動の「Cookie を同期」も使用可）".into(),
        );
        std::thread::spawn(move || {
            listen(BufReader::new(out), |said| {
                on_ui(move |app| app.window_said(turn, said))
            });
            on_ui(move |app| app.window_gone(turn));
        });
    }

    fn window_said(self: &Rc<Self>, turn: u64, said: Said) {
        // An answer of a window that was closed by logging out no longer counts.
        if self.window_turn.get() != turn {
            return;
        }
        match said {
            Said::Cookies(c) => self.import_login(From::Window(c)),
            Said::Missing(w) | Said::Failed(w) => self.say_login(format!("エラー: {w}")),
        }
    }

    fn window_gone(self: &Rc<Self>, turn: u64) {
        let mut w = self.login_window.borrow_mut();
        if let Some(mut gone) = w.take_if(|w| w.turn == turn) {
            drop(w);
            let _ = gone.child.wait();
            // Closed without a login: back to what was there before.
            if self.around.borrow().login.starts_with("ログイン完了後") && !self.signing_in.get()
            {
                self.sync_login();
            }
        }
    }

    pub fn sync_window(self: &Rc<Self>) {
        if !self
            .login_window
            .borrow_mut()
            .as_mut()
            .is_some_and(|w| w.ask("sync"))
        {
            self.say_login("エラー: ログインウィンドウが開いていません".into());
        }
    }

    /// After logging out: the window would sign in again by itself.
    pub fn forget_window(&self) {
        self.window_turn.set(self.window_turn.get() + 1);
        if let Some(mut w) = self.login_window.borrow_mut().take() {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
        if let Some(p) = &self.back.login_profile {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_window_says_is_understood() {
        let mut heard = vec![];
        listen(
            "noise\nmissing なし\ncookies\na\tb\nmissing x\nend\nfailed y\ncookies\ncut off"
                .as_bytes(),
            |s| heard.push(s),
        );
        assert_eq!(
            heard,
            [
                Said::Missing("なし".into()),
                Said::Cookies("a\tb\nmissing x\n".into()),
                Said::Failed("y".into())
            ]
        );
    }
}
