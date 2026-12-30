//! Plays back a list of inputs, to try the app and measure it without hands:
//! `--script "2000 click 400 220; 1000 wheel 600 400 -60; 500 key f; 0 log"`.
//! Each step waits its milliseconds first.
use std::rc::Rc;
use std::time::Duration;

use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Timer};

use crate::App;

pub fn run(app: &Rc<App>, script: &str) {
    let mut at = 0;
    for step in script.split(';') {
        let mut w = step.split_whitespace();
        at += w.next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        let words: Vec<String> = w.map(String::from).collect();
        let app = app.clone();
        Timer::single_shot(Duration::from_millis(at), move || act(&app, &words));
    }
}

fn act(app: &Rc<App>, words: &[String]) {
    let n = |i: usize| {
        words
            .get(i)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.)
    };
    let send = |e: WindowEvent| app.ui.window().dispatch_event(e);
    let position = LogicalPosition::new(n(1), n(2));
    let button = PointerEventButton::Left;
    match words.first().map_or("", |w| w.as_str()) {
        "move" => {
            app.wake();
            send(WindowEvent::PointerMoved { position })
        }
        "leave" => {
            app.sleep_tools();
            send(WindowEvent::PointerExited)
        }
        "down" => {
            app.pressed_at(n(1), n(2));
            send(WindowEvent::PointerPressed { position, button })
        }
        "up" => send(WindowEvent::PointerReleased { position, button }),
        "click" => {
            app.wake();
            app.pressed_at(n(1), n(2));
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerPressed { position, button });
            send(WindowEvent::PointerReleased { position, button });
        }
        "wheel" => send(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.,
            delta_y: n(3),
        }),
        "key" | "hold" | "let" => {
            let text: slint::SharedString = match words.get(1).map_or("", |w| w.as_str()) {
                "space" => " ".into(),
                "ctrl" => slint::platform::Key::Control.into(),
                "shift" => slint::platform::Key::Shift.into(),
                "enter" => slint::platform::Key::Return.into(),
                "downarrow" => slint::platform::Key::DownArrow.into(),
                "uparrow" => slint::platform::Key::UpArrow.into(),
                "rightarrow" => slint::platform::Key::RightArrow.into(),
                "esc" => slint::platform::Key::Escape.into(),
                k => k.into(),
            };
            // "hold ctrl" and "let ctrl" for what is pressed meanwhile.
            if words[0] != "let" {
                send(WindowEvent::KeyPressed { text: text.clone() });
            }
            if words[0] != "hold" {
                send(WindowEvent::KeyReleased { text });
            }
        }
        "menu" => {
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Right,
            });
            send(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            });
        }
        "text" => words[1..].join(" ").chars().for_each(|c| {
            send(WindowEvent::KeyPressed { text: c.into() });
            send(WindowEvent::KeyReleased { text: c.into() });
        }),
        // A setting by its name, as a click or a drag on it does it.
        "set" => app.s().invoke_set_click(words[1].as_str().into()),
        "slide" => app.s().invoke_set_slide(words[1].as_str().into(), n(2)),
        "fill" => app
            .s()
            .invoke_set_text(words[1].as_str().into(), words[2..].join(" ").into()),
        "size" => app
            .ui
            .window()
            .set_size(slint::LogicalSize::new(n(1), n(2))),
        "jump" => app.ui.invoke_page_jump(n(1)),
        "seek" => {
            app.s().invoke_seek_start();
            app.s().invoke_seek(n(1))
        }
        "volume" => app.set_volume(n(1)),
        "go" => app.go_name(&words[1]),
        "video" => app.toggle_video(),
        "theater" => app.s().invoke_toggle_theater(),
        "back" => app.go_back(),
        "forward" => app.go_forward(),
        "shot" => {
            if let Ok(s) = app.ui.window().take_snapshot() {
                let _ = image::save_buffer(
                    &words[1],
                    s.as_bytes(),
                    s.width(),
                    s.height(),
                    image::ColorType::Rgba8,
                );
            }
        }
        "log" => app.log(),
        #[cfg(feature = "account-test")]
        "order-test" => app.order_test(),
        #[cfg(feature = "account-test")]
        "ticks-test" => app.ticks_test(),
        #[cfg(feature = "account-test")]
        "list-test" => app.list_test(words[1].clone(), words[2].clone()),
        #[cfg(feature = "account-test")]
        "account-test" => app.account_test(words[1].clone(), words[2].clone()),
        "more" => app.more(&words[1]),
        "close" => app.close_window(),
        "keyset" => app.change_key(
            words.get(1).map_or("", |w| w),
            words.get(2).map_or("open", |w| w),
        ),
        "tray" => crate::tray::chosen(&words[1]),
        "take" => eprintln!(
            "take: {:?}",
            app.take_settings(&std::fs::read_to_string(&words[1]).unwrap_or_default())
        ),
        "sleep" => app.set_sleep(n(1) as i32),
        "quit" => {
            let _ = slint::quit_event_loop();
        }
        other => eprintln!("script: unknown step {other:?}"),
    }
}
