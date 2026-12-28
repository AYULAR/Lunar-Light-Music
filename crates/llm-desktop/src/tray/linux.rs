//! The icon in the tray of a Linux desktop: a StatusNotifierItem with its menu, spoken
//! straight over the session bus, so that no GTK has to be loaded for it.
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use zbus::zvariant::{ObjectPath, OwnedValue, Structure, Value};

use super::{chosen, MENU};
use crate::{on_ui, App, Back};

type Props = HashMap<String, OwnedValue>;
type Pixmap = (i32, i32, Vec<u8>);

struct Item {
    icon: Vec<Pixmap>,
}
struct Menu;

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        on_ui(App::show_window);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {}
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _way: &str) {}
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "lunar-light-music"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Lunar Light Music"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        self.icon.clone()
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<Pixmap>, String, String) {
        (
            String::new(),
            vec![],
            "Lunar Light Music".into(),
            String::new(),
        )
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked("/MenuBar")
    }
}

/// Entry 0 is the menu itself, the others are numbered from 1.
fn props(id: i32) -> Props {
    let own = |v: Value<'static>| OwnedValue::try_from(v).expect("no file is in it");
    let mut p = Props::new();
    match id {
        0 => {
            p.insert("children-display".into(), own("submenu".into()));
        }
        _ => match MENU.get(id as usize - 1) {
            Some((_, "")) => {
                p.insert("type".into(), own("separator".into()));
            }
            Some((_, label)) => {
                p.insert("label".into(), own((*label).into()));
            }
            None => {}
        },
    }
    p
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(
        &self,
        parent: i32,
        depth: i32,
        _names: Vec<String>,
    ) -> (u32, (i32, Props, Vec<OwnedValue>)) {
        let children = if parent == 0 && depth != 0 {
            (1..=MENU.len() as i32)
                .filter_map(|i| {
                    OwnedValue::try_from(Value::from(Structure::from((
                        i,
                        props(i),
                        Vec::<OwnedValue>::new(),
                    ))))
                    .ok()
                })
                .collect()
        } else {
            vec![]
        };
        (1, (parent, props(parent), children))
    }
    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Props)> {
        let all = if ids.is_empty() {
            (0..=MENU.len() as i32).collect()
        } else {
            ids
        };
        all.into_iter()
            .filter(|i| (0..=MENU.len() as i32).contains(i))
            .map(|i| (i, props(i)))
            .collect()
    }
    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let known = (0..=MENU.len() as i32)
            .contains(&id)
            .then(|| props(id).remove(&name))
            .flatten();
        known.ok_or_else(|| zbus::fdo::Error::InvalidArgs(name))
    }
    fn event(&self, id: i32, kind: String, _data: Value<'_>, _time: u32) {
        if kind == "clicked" {
            if let Some((what, _)) = usize::try_from(id - 1).ok().and_then(|i| MENU.get(i)) {
                chosen(what);
            }
        }
    }
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, kind, data, time) in events {
            self.event(id, kind, data.into(), time);
        }
        vec![]
    }
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }
    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (vec![], vec![])
    }
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        vec![]
    }
}

#[zbus::proxy(
    interface = "org.kde.StatusNotifierWatcher",
    default_service = "org.kde.StatusNotifierWatcher",
    default_path = "/StatusNotifierWatcher"
)]
trait Watcher {
    fn register_status_notifier_item(&self, service: &str) -> zbus::Result<()>;
}

/// Serves until the task is stopped.
pub async fn serve(back: Arc<Back>) {
    if let Err(e) = run(&back).await {
        eprintln!("tray: {e}");
    }
    back.tray_there.store(false, Ordering::Release);
}

async fn run(back: &Back) -> zbus::Result<()> {
    let (w, h, rgba) = super::icon();
    // Each point as alpha, red, green, blue.
    let argb = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [a, r, g, b])
        .collect();
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let conn = zbus::connection::Builder::session()?
        .name(name.as_str())?
        .serve_at(
            "/StatusNotifierItem",
            Item {
                icon: vec![(w as i32, h as i32, argb)],
            },
        )?
        .serve_at("/MenuBar", Menu)?
        .build()
        .await?;
    let watcher = WatcherProxy::new(&conn).await?;
    // The desktop's bar may start later or again: then the icon is announced anew.
    let mut owner = watcher.inner().receive_owner_changed().await?;
    back.tray_there.store(
        watcher.register_status_notifier_item(&name).await.is_ok(),
        Ordering::Release,
    );
    loop {
        let next = std::future::poll_fn(|cx| {
            zbus::export::futures_core::Stream::poll_next(std::pin::Pin::new(&mut owner), cx)
        })
        .await;
        let Some(there) = next else { return Ok(()) };
        let ok = there.is_some() && watcher.register_status_notifier_item(&name).await.is_ok();
        back.tray_there.store(ok, Ordering::Release);
        if !ok {
            // Without an icon a hidden window could not be brought back.
            on_ui(App::show_if_hidden);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_has_a_line_for_each_entry() {
        let (_, (id, root, lines)) = Menu.get_layout(0, -1, vec![]);
        assert_eq!((id, lines.len()), (0, MENU.len()));
        assert!(root.contains_key("children-display"));
        assert!(props(1).contains_key("label") && props(2).contains_key("type"));
        assert!(
            Menu.get_property(99, "label".into()).is_err()
                && Menu.get_property(-4, "label".into()).is_err()
        );
    }
}
