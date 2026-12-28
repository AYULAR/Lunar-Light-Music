//! Windows' own media controls (volume overlay, lock screen), its notifications, and
//! the media keys. None of this could be tried on a real Windows yet.
use llm_core::{PlaybackSnapshot, PlaybackStatus};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use windows::core::{w, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls as Controls,
    SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs as Pressed,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastTemplateType};

use crate::on_ui;

pub struct Smtc {
    controls: Controls,
    song: Option<String>,
    status: Option<MediaPlaybackStatus>,
}

impl Smtc {
    pub fn new(window: &slint::Window) -> Option<Self> {
        let hwnd = window.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        })??;
        Self::make(HWND(hwnd as *mut _))
            .map_err(|e| eprintln!("smtc: {e}"))
            .ok()
    }

    fn make(hwnd: HWND) -> windows::core::Result<Self> {
        let interop = windows::core::factory::<Controls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: the handle is that of the app's own open window.
        let c: Controls = unsafe { interop.GetForWindow(hwnd)? };
        c.SetIsEnabled(true)?;
        c.SetIsPlayEnabled(true)?;
        c.SetIsPauseEnabled(true)?;
        c.SetIsNextEnabled(true)?;
        c.SetIsPreviousEnabled(true)?;
        c.SetIsStopEnabled(true)?;
        c.ButtonPressed(&TypedEventHandler::<Controls, Pressed>::new(|_, args| {
            if let Some(b) = args.as_ref().and_then(|a| a.Button().ok()) {
                match b {
                    Button::Play => on_ui(|a| a.set_playing(true)),
                    Button::Pause | Button::Stop => on_ui(|a| a.set_playing(false)),
                    Button::Next => on_ui(|a| a.step_queue(true)),
                    Button::Previous => on_ui(|a| a.s().invoke_prev()),
                    _ => {}
                }
            }
            Ok(())
        }))?;
        Ok(Self {
            controls: c,
            song: None,
            status: None,
        })
    }

    pub fn tell(&mut self, snap: &PlaybackSnapshot) {
        let status = match snap.status {
            PlaybackStatus::Playing => MediaPlaybackStatus::Playing,
            PlaybackStatus::Paused => MediaPlaybackStatus::Paused,
            PlaybackStatus::Loading => MediaPlaybackStatus::Changing,
            _ => MediaPlaybackStatus::Stopped,
        };
        if self.status != Some(status) {
            self.status = Some(status);
            let _ = self.controls.SetPlaybackStatus(status);
        }
        let id = snap.current_track.as_ref().map(|t| t.id.clone());
        if self.song != id {
            self.song = id;
            let _ = self.tell_song(snap);
        }
    }

    fn tell_song(&self, snap: &PlaybackSnapshot) -> windows::core::Result<()> {
        let up = self.controls.DisplayUpdater()?;
        up.ClearAll()?;
        if let Some(t) = &snap.current_track {
            up.SetType(MediaPlaybackType::Music)?;
            let music = up.MusicProperties()?;
            music.SetTitle(&HSTRING::from(&t.title))?;
            music.SetArtist(&HSTRING::from(t.artists.join(", ")))?;
            if let Some(a) = &t.album {
                music.SetAlbumTitle(&HSTRING::from(a))?;
            }
            if let Some(url) = t.thumbnail_url.as_ref().filter(|u| u.starts_with("http")) {
                if let Ok(pic) = Uri::CreateUri(&HSTRING::from(url))
                    .and_then(|u| RandomAccessStreamReference::CreateFromUri(&u))
                {
                    up.SetThumbnail(&pic)?;
                }
            }
        }
        up.Update()
    }
}

/// Windows shows notifications only from apps it knows by a name.
const APP: &str = "LunarLightMusic.Desktop";

pub fn notify(title: &str, body: &str) -> windows::core::Result<()> {
    let name: Vec<u16> = "Lunar Light Music\0".encode_utf16().collect();
    // SAFETY: the text outlives the call, and its length is given in bytes.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\AppUserModelId\\LunarLightMusic.Desktop"),
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            (name.len() * 2) as u32,
        )
        .ok()?;
    }
    let xml: XmlDocument =
        ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (i, words) in [title, body].iter().enumerate() {
        lines
            .Item(i as u32)?
            .AppendChild(&xml.CreateTextNode(&HSTRING::from(*words))?)?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    // The next song takes the place of the one before.
    toast.SetTag(&HSTRING::from("song"))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?.Show(&toast)
}
