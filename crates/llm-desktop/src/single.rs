//! Only one window: a second start brings the first one to the front and ends.
use std::io;

use crate::{on_ui, App};

#[cfg(unix)]
pub async fn first() -> io::Result<bool> {
    use tokio::net::{UnixListener, UnixStream};
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| cfg!(target_os = "macos").then(std::env::temp_dir))
    else {
        return Ok(true);
    };
    let at = dir.join("lunar-light-music.sock");
    if UnixStream::connect(&at).await.is_ok() {
        return Ok(false);
    }
    // Left over from a start that did not end properly.
    let _ = std::fs::remove_file(&at);
    let door = UnixListener::bind(&at)?;
    tokio::spawn(async move {
        while door.accept().await.is_ok() {
            on_ui(App::show_window);
        }
    });
    Ok(true)
}

#[cfg(windows)]
pub async fn first() -> io::Result<bool> {
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
    let name = format!(
        r"\\.\pipe\lunar-light-music-{}",
        std::env::var("USERNAME").unwrap_or_default()
    );
    let mut door = match ServerOptions::new().first_pipe_instance(true).create(&name) {
        Ok(d) => d,
        Err(_) => return Ok(ClientOptions::new().open(&name).is_err()),
    };
    tokio::spawn(async move {
        while door.connect().await.is_ok() {
            on_ui(App::show_window);
            match ServerOptions::new().create(&name) {
                Ok(next) => door = next,
                Err(_) => return,
            }
        }
    });
    Ok(true)
}
