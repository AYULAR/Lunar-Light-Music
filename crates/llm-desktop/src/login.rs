//! Signing in with the cookies of a browser, and what a signed-in account changes.
//! They are kept in the system's keyring, or in a private file where there is none.
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use llm_storage::AuthProvider;
use llm_ytm::cookies::{import_cookies_from_browser, AuthenticatedYtmClient, CookieJar};

use crate::{on_ui, App, Back};

pub struct Login {
    pub client: AuthenticatedYtmClient,
    pub name: Option<String>,
    provider: AuthProvider,
    jar: CookieJar,
}

pub enum From {
    Browser(String),
    File(String),
    Header(String),
    /// From the window to sign in.
    Window(String),
}

fn provider_name(p: AuthProvider) -> &'static str {
    match p {
        AuthProvider::BrowserImport => "browserImport",
        AuthProvider::CookiesFile => "cookiesFile",
        AuthProvider::HeaderPaste => "headerPaste",
        AuthProvider::WebViewLogin => "webViewLogin",
    }
}

impl Login {
    fn status(&self) -> String {
        let who = self
            .name
            .as_ref()
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        format!(
            "認証済み{who} [{} / 0600 File]",
            provider_name(self.provider)
        )
    }

    /// Which cookies are there, never what they hold.
    fn diagnosis(&self) -> Vec<String> {
        let d = self.jar.diagnostic();
        let list = |k: &[String]| {
            if k.is_empty() {
                "なし".to_string()
            } else {
                k.join("  ")
            }
        };
        let mut out = vec![
            format!(
                "合計: {} 件 (HttpOnly: {} 件)",
                d.total_youtube_cookies, d.http_only_count
            ),
            format!("検出キー: {}", list(&d.present_keys)),
        ];
        if !d.missing_keys.is_empty() {
            out.push(format!("不足キー: {}", d.missing_keys.join(", ")));
        }
        out
    }
}

impl Back {
    pub fn client(&self) -> Option<AuthenticatedYtmClient> {
        self.login
            .lock()
            .unwrap()
            .as_ref()
            .map(|l| l.client.clone())
    }

    pub fn account(&self) -> String {
        self.login
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|l| l.name.clone())
            .unwrap_or_default()
    }

    /// The login of last time, without asking the network.
    pub fn restore_login(&self) {
        let Some(auth) = &self.auth else { return };
        let Some(jar) = auth
            .load_netscape_cookies()
            .map(|c| CookieJar::parse_netscape(&c))
            .filter(|j| j.is_authenticated())
        else {
            return;
        };
        let meta = auth.load_meta();
        if let Some(r) = &self.resolver {
            r.set_cookie_path(auth.materialize_temp_cookie_file().ok().flatten());
        }
        *self.login.lock().unwrap() = Some(Login {
            client: AuthenticatedYtmClient::new(jar.clone()),
            name: meta.as_ref().and_then(|m| m.account_name.clone()),
            provider: meta.map_or(AuthProvider::CookiesFile, |m| m.provider),
            jar,
        });
    }

    async fn sign_in(&self, from: From) -> Result<(), String> {
        let auth = self.auth.as_ref().ok_or("この状態ではログインできません")?;
        let (jar, provider, browser) = match from {
            From::Browser(b) => {
                let (tmp, name) = (auth.ytdlp_runtime_cookie_path(), b.clone());
                let jar =
                    tokio::task::spawn_blocking(move || import_cookies_from_browser(&name, &tmp))
                        .await
                        .map_err(|e| e.to_string())??;
                (jar, AuthProvider::BrowserImport, Some(b))
            }
            From::File(p) => (
                CookieJar::load_from_file(&PathBuf::from(p))?,
                AuthProvider::CookiesFile,
                None,
            ),
            From::Window(c) => (
                CookieJar::parse_netscape(&c),
                AuthProvider::WebViewLogin,
                None,
            ),
            From::Header(h) => (CookieJar::parse_header(&h), AuthProvider::HeaderPaste, None),
        };
        if !jar.is_authenticated() {
            return Err("必須 Cookie (SAPISID) が見つかりませんでした".into());
        }
        let client = AuthenticatedYtmClient::new(jar.clone());
        let name = client
            .verify_account()
            .await
            .ok()
            .filter(|a| a.signed_in)
            .and_then(|a| a.account_name);
        auth.save_netscape_cookies(&jar.to_netscape(), provider, browser, name.clone())?;
        if let Some(r) = &self.resolver {
            r.set_cookie_path(auth.materialize_temp_cookie_file().ok().flatten());
        }
        *self.login.lock().unwrap() = Some(Login {
            client,
            name,
            provider,
            jar,
        });
        Ok(())
    }
}

impl App {
    /// Takes over what the settings page says about the login.
    pub fn sync_login(&self) {
        let (words, lines) = self
            .back
            .login
            .lock()
            .unwrap()
            .as_ref()
            .map_or((String::new(), vec![]), |l| (l.status(), l.diagnosis()));
        let mut a = self.around.borrow_mut();
        (a.login, a.diagnosis) = (words, lines);
        drop(a);
        self.refresh_if_open();
    }

    pub fn say_login(&self, words: String) {
        self.around.borrow_mut().login = words;
        self.refresh_if_open();
    }

    pub fn import_login(self: &Rc<Self>, from: From) {
        if self.signing_in.replace(true) {
            return;
        }
        let header = matches!(from, From::Header(_));
        self.say_login(match &from {
            From::Browser(b) => format!("{b} から取得中..."),
            _ => "確認中...".into(),
        });
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let done = back.sign_in(from).await;
            on_ui(move |app| {
                app.signing_in.set(false);
                if header {
                    app.s().set_field_reset(app.s().get_field_reset() + 1);
                }
                match done {
                    Ok(()) => {
                        app.sync_login();
                        app.account_changed();
                    }
                    Err(e) => app.say_login(format!("エラー: {e}")),
                }
            });
        });
    }

    pub fn logout(self: &Rc<Self>) {
        self.forget_window();
        if let Some(a) = &self.back.auth {
            let _ = a.clear();
        }
        if let Some(r) = &self.back.resolver {
            r.set_cookie_path(None);
        }
        if let Some(db) = &self.back.db {
            let _ = db.clear_liked();
        }
        *self.back.login.lock().unwrap() = None;
        self.s().set_liked(false);
        self.sync_login();
        self.account_changed();
    }

    /// Home and the pages belong to an account.
    fn account_changed(self: &Rc<Self>) {
        self.pages.borrow_mut().forget();
        *self.more.borrow_mut() = None;
        *self.home_page.borrow_mut() = None;
        if let Some(h) = &self.back.home {
            h.clear();
        }
        self.sections.set_vec(vec![]);
        self.quick.set_vec(vec![]);
        self.login_turn.set(self.login_turn.get() + 1);
        *self.lists.borrow_mut() = Default::default();
        self.refresh_lists();
        self.fetch_home();
    }

    // ---- likes ----

    fn show_like(&self, id: &str, liked: bool) {
        if let Some(db) = &self.back.db {
            let _ = db.set_liked(id, liked);
        }
        if self.s().get_id() == id {
            self.s().set_liked(liked);
        }
    }

    pub fn toggle_like(self: &Rc<Self>) {
        let id = self.s().get_id().to_string();
        if id.is_empty() {
            return;
        }
        let liked = !self.s().get_liked();
        let edit = self.like_edits.get() + 1;
        self.like_edits.set(edit);
        self.show_like(&id, liked);
        let Some(client) = self.back.client() else {
            return;
        };
        self.back.rt.spawn(async move {
            if client.rate_track(&id, liked).await.is_err() {
                // Shows again what the account has.
                on_ui(move |app| {
                    if app.like_edits.get() == edit {
                        app.show_like(&id, !liked)
                    }
                });
            }
        });
    }

    /// Whether the account likes a song that has just started.
    pub fn load_like(self: &Rc<Self>, id: &str) {
        let known = self
            .back
            .db
            .as_ref()
            .is_some_and(|d| d.liked_ids().contains(id));
        self.s().set_liked(known);
        let Some(client) = self.back.client() else {
            return;
        };
        let (id, edits) = (id.to_string(), self.like_edits.get());
        self.back.rt.spawn(async move {
            // Songs that are only skipped past are not asked for.
            tokio::time::sleep(Duration::from_millis(700)).await;
            let (tx, rx) = tokio::sync::oneshot::channel();
            let playing = id.clone();
            on_ui(move |app| {
                let _ = tx.send(app.s().get_id() == playing.as_str());
            });
            if !rx.await.unwrap_or(false) {
                return;
            }
            if let Ok(Some(liked)) = client.fetch_liked(&id).await {
                on_ui(move |app| {
                    if app.like_edits.get() == edits {
                        app.show_like(&id, liked)
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_never_shows_what_its_cookies_hold() {
        let jar = CookieJar::parse_header("SAPISID=geheim1; __Secure-1PSID=geheim2; PREF=x");
        let l = Login {
            client: AuthenticatedYtmClient::new(jar.clone()),
            name: Some("ゆめ".into()),
            provider: AuthProvider::HeaderPaste,
            jar,
        };
        let all = format!("{} {}", l.status(), l.diagnosis().join(" "));
        assert!(
            all.contains("認証済み (ゆめ) [headerPaste / 0600 File]") && all.contains("SAPISID")
        );
        assert!(!all.contains("geheim"));
    }
}
