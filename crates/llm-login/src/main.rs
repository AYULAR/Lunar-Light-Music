//! The window to sign in to YouTube Music. A program of its own, so that the player never
//! carries a browser: it runs only while the window is open. It is started by the player with
//! the folder for its profile, takes "show" and "sync" on its standard input and gives the
//! cookies on its standard output; they are never written to a file or shown here.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::cookie::{Cookie, Expiration};
use wry::{WebContext, WebView, WebViewBuilder};

const START: &str = "https://music.youtube.com/";
const LOOK_EVERY: Duration = Duration::from_secs(2);

enum Ask {
    Show,
    Sync,
    /// The player is gone.
    Quit,
}

fn is_key(name: &str) -> bool {
    matches!(name, "SAPISID" | "__Secure-1PAPISID" | "__Secure-3PAPISID")
}

fn of_youtube(domain: &str) -> bool {
    let d = domain.trim_start_matches('.').to_ascii_lowercase();
    d == "youtube.com" || d.ends_with(".youtube.com")
}

/// The cookies of YouTube: by address first, then, for WebView2, out of all of them.
fn cookies(view: &WebView) -> Vec<Cookie<'static>> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    let mut take = |list: Vec<Cookie<'static>>, out: &mut Vec<Cookie<'static>>| {
        for c in list {
            if seen.insert((
                c.name().to_string(),
                c.domain().unwrap_or_default().to_string(),
                c.path().unwrap_or_default().to_string(),
            )) {
                out.push(c);
            }
        }
    };
    for at in [START, "https://www.youtube.com/"] {
        take(view.cookies_for_url(at).unwrap_or_default(), &mut out);
    }
    if !out.iter().any(|c| is_key(c.name())) {
        let all = view.cookies().unwrap_or_default();
        take(
            all.into_iter()
                .filter(|c| of_youtube(c.domain().unwrap_or_default()))
                .collect(),
            &mut out,
        );
    }
    out
}

/// One line of a cookies.txt; nothing for a cookie that would break the line.
fn line(c: &Cookie) -> Option<String> {
    // The dot in front is not given; YouTube sets its login for all of its hosts.
    let domain = match c.domain() {
        None | Some("youtube.com") => ".youtube.com",
        Some(d) => d,
    };
    let expires = match c.expires() {
        Some(Expiration::DateTime(t)) => t.unix_timestamp().max(0),
        _ => 0,
    };
    let yes = |b: bool| if b { "TRUE" } else { "FALSE" };
    let parts = [
        domain,
        yes(domain.starts_with('.')),
        c.path().unwrap_or("/"),
        yes(c.secure().unwrap_or(false)),
        &expires.to_string(),
        c.name(),
        c.value(),
    ]
    .map(String::from);
    if parts.iter().any(|p| p.contains(['\t', '\n', '\r'])) {
        return None;
    }
    Some(format!(
        "{}{}",
        if c.http_only().unwrap_or(false) {
            "#HttpOnly_"
        } else {
            ""
        },
        parts.join("\t")
    ))
}

/// Says that no login is there yet, with the names of the cookies only.
fn missing(list: &[Cookie]) -> String {
    let mut names: Vec<&str> = list.iter().map(|c| c.name()).collect();
    names.sort();
    names.dedup();
    names.truncate(10);
    let hidden = list
        .iter()
        .filter(|c| c.http_only().unwrap_or(false))
        .count();
    format!(
        "ログイン Cookie (SAPISID) が未検出です (検出: {}件, HttpOnly: {}件, cookies: [{}])",
        list.len(),
        hidden,
        names.join(", ")
    )
}

fn say(words: &str) -> bool {
    let mut out = std::io::stdout().lock();
    out.write_all(words.as_bytes())
        .and_then(|_| out.flush())
        .is_ok()
}

fn main() {
    let Some(profile) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("lunar-login is started by the player");
        std::process::exit(2);
    };
    let events = EventLoopBuilder::<Ask>::with_user_event().build();
    let asks = events.create_proxy();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            let ask = match l.as_str() {
                "show" => Ask::Show,
                "sync" => Ask::Sync,
                _ => continue,
            };
            if asks.send_event(ask).is_err() {
                return;
            }
        }
        let _ = asks.send_event(Ask::Quit);
    });
    let window = WindowBuilder::new()
        .with_title("YouTube Music ログイン")
        .with_inner_size(LogicalSize::new(520., 720.))
        .build(&events);
    let window = window.unwrap_or_else(|e| fail(&e.to_string()));
    let mut context = WebContext::new(Some(profile));
    let builder = WebViewBuilder::new_with_web_context(&mut context).with_url(START);
    // The web view of macOS leaves out the version of Safari it is, and is then turned away.
    #[cfg(target_os = "macos")]
    let builder = builder.with_user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Safari/605.1.15");
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window);
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("a window has a box"))
    };
    let view = view.unwrap_or_else(|e| fail(&e.to_string()));
    #[cfg(feature = "fake")]
    let started = Instant::now();
    let mut busy = false;
    events.run(move |event, _, flow| {
        let _ = &context;
        let mut look = false;
        let mut asked = false;
        match event {
            Event::NewEvents(StartCause::Init) => {
                *flow = ControlFlow::WaitUntil(Instant::now() + LOOK_EVERY)
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => look = true,
            Event::UserEvent(Ask::Show) => {
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(Ask::Sync) => (look, asked) = (true, true),
            Event::UserEvent(Ask::Quit)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            _ => {}
        }
        // Reading the cookies lets other events through.
        if !look || std::mem::replace(&mut busy, true) {
            return;
        }
        #[cfg(feature = "fake")]
        if started.elapsed() > Duration::from_secs(5) {
            for n in ["SAPISID", "__Secure-1PSID"] {
                let c = Cookie::build((n, "made-up"))
                    .domain(".youtube.com")
                    .path("/")
                    .secure(true)
                    .http_only(n != "SAPISID")
                    .build();
                let _ = view.set_cookie(&c);
            }
        }
        let list = cookies(&view);
        busy = false;
        *flow = ControlFlow::WaitUntil(Instant::now() + LOOK_EVERY);
        if list.iter().any(|c| is_key(c.name())) {
            let lines: Vec<String> = list.iter().filter_map(line).collect();
            say(&format!("cookies\n{}\nend\n", lines.join("\n")));
            *flow = ControlFlow::Exit;
        } else if asked && !say(&format!("missing {}\n", missing(&list))) {
            *flow = ControlFlow::Exit;
        }
    });
}

fn fail(why: &str) -> ! {
    say(&format!("failed {}\n", why.replace('\n', " ")));
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_become_lines() {
        let c = Cookie::build(("SAPISID", "v"))
            .domain(".youtube.com")
            .path("/")
            .secure(true)
            .http_only(true)
            .build();
        assert_eq!(
            line(&c).unwrap(),
            "#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tv"
        );
        let music = Cookie::build(("a", "b"))
            .domain("music.youtube.com")
            .path("/")
            .build();
        assert_eq!(
            line(&music).unwrap(),
            "music.youtube.com\tFALSE\t/\tFALSE\t0\ta\tb"
        );
        assert!(line(&Cookie::new("a", "b\tc")).is_none());
        assert!(!missing(&[c]).contains("\tv"));
    }

    #[test]
    fn only_youtube_counts() {
        assert!(of_youtube(".youtube.com") && of_youtube("music.YouTube.com"));
        assert!(!of_youtube("notyoutube.com") && !of_youtube("youtube.com.example.org"));
    }
}
