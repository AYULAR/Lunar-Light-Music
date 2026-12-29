//! Opens the app when the user signs in to the computer. Only what the system itself has
//! written down counts, so there is no setting that could say something else.
use std::path::PathBuf;

/// What to start: an AppImage is a file of its own, not what it holds while it runs.
fn program() -> Result<PathBuf, String> {
    crate::update::image().map_or_else(|| std::env::current_exe().map_err(|e| e.to_string()), Ok)
}

pub fn is_on() -> bool {
    system::is_on()
}

pub fn set(on: bool) -> Result<(), String> {
    if on {
        system::add(&program()?)
    } else {
        system::remove()
    }
}

#[cfg(not(windows))]
fn put(at: &std::path::Path, text: &str) -> Result<(), String> {
    let dir = at.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(at, text))
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn take(at: &std::path::Path) -> Result<(), String> {
    match std::fs::remove_file(at) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::path::{Path, PathBuf};

    fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("autostart/lunar-light-music.desktop"))
    }

    /// Quoted twice: for the command, and for the text of the file.
    pub fn entry(program: &Path) -> Result<String, String> {
        let path = program.to_str().ok_or("not a readable path")?;
        if path.contains(['\n', '\r']) {
            return Err("not a readable path".into());
        }
        let mut quoted = String::new();
        for c in path.chars() {
            match c {
                '\\' => quoted.push_str("\\\\\\\\"),
                '"' | '`' | '$' => {
                    quoted.push_str("\\\\");
                    quoted.push(c);
                }
                '%' => quoted.push_str("%%"),
                c => quoted.push(c),
            }
        }
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName=Lunar Light Music\nExec=\"{quoted}\"\nTerminal=false\n"
        ))
    }

    /// The settings of a desktop turn an entry off without taking it away.
    pub fn counts(text: &str) -> bool {
        !text.lines().any(|l| {
            let l = l.replace(' ', "").to_lowercase();
            l == "hidden=true" || l == "x-gnome-autostart-enabled=false"
        })
    }

    pub fn is_on() -> bool {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .is_some_and(|t| counts(&t))
    }
    pub fn add(program: &Path) -> Result<(), String> {
        super::put(&file().ok_or("no folder for settings")?, &entry(program)?)
    }
    pub fn remove() -> Result<(), String> {
        super::take(&file().ok_or("no folder for settings")?)
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::path::{Path, PathBuf};

    const NAME: &str = "com.ayular.lunar-light-music";

    fn file() -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(format!("Library/LaunchAgents/{NAME}.plist")))
    }

    fn entry(program: &Path) -> Result<String, String> {
        let path = program
            .to_str()
            .ok_or("not a readable path")?
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{NAME}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{path}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#
        ))
    }

    pub fn is_on() -> bool {
        file().is_some_and(|f| f.is_file())
    }
    pub fn add(program: &Path) -> Result<(), String> {
        super::put(&file().ok_or("no home folder")?, &entry(program)?)
    }
    pub fn remove() -> Result<(), String> {
        super::take(&file().ok_or("no home folder")?)
    }
}

#[cfg(windows)]
mod system {
    use std::path::Path;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
        RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    };

    const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    /// Where the Task Manager notes what the user has turned off there.
    const ALLOWED: PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    /// The uninstaller takes the value of this name away.
    const NAME: PCWSTR = w!("Lunar Light Music");

    pub fn is_on() -> bool {
        // SAFETY: the sizes given are those of the places written to.
        unsafe {
            if RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                None,
                None,
                None,
            )
            .is_err()
            {
                return false;
            }
            let (mut state, mut size) = ([0u8; 12], 12u32);
            let known = RegGetValueW(
                HKEY_CURRENT_USER,
                ALLOWED,
                NAME,
                RRF_RT_REG_BINARY,
                None,
                Some(state.as_mut_ptr().cast()),
                Some(&mut size),
            );
            // An odd first byte means off.
            known.is_err() || state[0] & 1 == 0
        }
    }

    fn forget(key: PCWSTR) -> Result<(), String> {
        // SAFETY: both names are constants that end in a zero.
        let done = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, NAME) };
        if done == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        done.ok().map_err(|e| e.to_string())
    }

    pub fn add(program: &Path) -> Result<(), String> {
        let line: Vec<u16> = format!("\"{}\"\0", program.display())
            .encode_utf16()
            .collect();
        forget(ALLOWED)?;
        // SAFETY: the text outlives the call, and its length is given in bytes.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ.0,
                Some(line.as_ptr().cast()),
                (line.len() * 2) as u32,
            )
        }
        .ok()
        .map_err(|e| e.to_string())
    }
    pub fn remove() -> Result<(), String> {
        forget(RUN)?;
        forget(ALLOWED)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::system::{counts, entry};

    #[test]
    fn odd_paths_are_quoted() {
        let e = entry("/a b/50% $x\\y\".AppImage".as_ref()).unwrap();
        assert!(
            e.contains(r#"Exec="/a b/50%% \\$x\\\\y\\".AppImage""#),
            "{e}"
        );
        assert!(entry("/a\nExec=b".as_ref()).is_err());
    }

    #[test]
    fn an_entry_turned_off_elsewhere_is_off() {
        assert!(counts(&entry("/a".as_ref()).unwrap()));
        assert!(!counts("[Desktop Entry]\nExec=a\nHidden=true\n"));
        assert!(!counts("X-GNOME-Autostart-enabled=false"));
    }
}
