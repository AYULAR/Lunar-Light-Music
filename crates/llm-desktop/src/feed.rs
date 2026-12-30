//! Hands a file from the network to ffmpeg. YouTube only gives it out in small parts, which
//! ffmpeg does not ask for by itself, so it reads from this program, on this computer only.
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_RANGE, RANGE};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PART: u64 = 1 << 20;
/// So much of the beginning is kept.
const HEAD: u64 = 256 << 10;

/// Asks for a new address of the same file; one sometimes stops being good while it is read.
pub type Again = Arc<dyn Fn() -> Option<String> + Send + Sync>;

struct Source {
    web: reqwest::Client,
    now: tokio::sync::Mutex<String>,
    again: Again,
    /// The beginning of the file as far as it was read, and the length of all of it.
    head: std::sync::Mutex<(Vec<u8>, u64)>,
}

impl Source {
    fn keep(&self, at: u64, data: &[u8], all: u64) {
        let mut head = self.head.lock().unwrap();
        if at == head.0.len() as u64 && at < HEAD {
            head.0.extend_from_slice(data);
            head.1 = all;
        }
    }

    /// Another address than `old`, which was refused.
    async fn renew(&self, old: &str) {
        let mut now = self.now.lock().await;
        if *now == old {
            let again = self.again.clone();
            if let Ok(Some(new)) = tokio::task::spawn_blocking(move || again()).await {
                *now = new;
            }
        }
    }
}

/// Gives the file out until it is dropped.
pub struct Feed {
    pub url: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Feed {
    pub async fn start(from: String, again: Again) -> Result<Self, String> {
        let door = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| e.to_string())?;
        let port = door.local_addr().map_err(|e| e.to_string())?.port();
        // Only who was told the name gets the file.
        let name = format!("/{:032x}", secret());
        let url = format!("http://127.0.0.1:{port}{name}");
        let web = llm_core::web()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        let source = Arc::new(Source {
            web,
            now: tokio::sync::Mutex::new(from),
            again,
            head: Default::default(),
        });
        let task = tokio::spawn(async move {
            // Ends with this task.
            let mut calls = tokio::task::JoinSet::new();
            while let Ok((s, _)) = door.accept().await {
                while calls.try_join_next().is_some() {}
                let (source, name) = (source.clone(), name.clone());
                calls.spawn(async move { answer(s, &source, &name).await });
            }
        });
        Ok(Self { url, task })
    }
}

fn secret() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish() as u128
    };
    half() << 64 | half()
}

/// Where a request wants to begin, if it is one for `name`.
fn wanted(head: &str, name: &str) -> Option<u64> {
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    if first.next()? != "GET" || first.next()? != name {
        return None;
    }
    let range = lines.find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("range").then(|| v.trim())
    });
    match range {
        Some(r) => r.strip_prefix("bytes=")?.split('-').next()?.parse().ok(),
        None => Some(0),
    }
}

/// The part from `at` on, as it begins to come, and the length of the whole file.
async fn part(source: &Source, at: u64) -> Result<(reqwest::Response, u64), String> {
    let mut last = String::new();
    for wait in [0, 300, 1500, 4000] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let range = format!("bytes={at}-{}", at + PART - 1);
        let from = source.now.lock().await.clone();
        let r = match source.web.get(&from).header(RANGE, range).send().await {
            Ok(r) if r.status().as_u16() == 206 => r,
            Ok(r) => {
                last = r.status().to_string();
                if matches!(r.status().as_u16(), 403 | 410) {
                    source.renew(&from).await;
                }
                continue;
            }
            Err(e) => {
                last = e.without_url().to_string();
                continue;
            }
        };
        let all = r
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse().ok())
            .ok_or("no length")?;
        return Ok((r, all));
    }
    Err(last)
}

fn begins(at: u64, all: u64) -> String {
    format!(
        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {at}-{}/{all}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        all - 1,
        all - at
    )
}

async fn answer(mut s: TcpStream, source: &Source, name: &str) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
        match s.read_u8().await {
            Ok(b) => head.push(b),
            Err(_) => return,
        }
    }
    let Some(mut at) = wanted(&String::from_utf8_lossy(&head), name) else {
        let _ = s
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    };
    let mut told = false;
    // Every start reads the beginning of the file first, which says where everything is.
    let (known, all) = {
        let head = source.head.lock().unwrap();
        let from = (at as usize).min(head.0.len());
        (head.0[from..].to_vec(), head.1)
    };
    if !known.is_empty() {
        told = true;
        if s.write_all(begins(at, all).as_bytes()).await.is_err() {
            return;
        }
        if s.write_all(&known).await.is_err() {
            return;
        }
        at += known.len() as u64;
        if at >= all {
            return;
        }
    }
    let mut fails = 0;
    loop {
        let (mut data, all) = match part(source, at).await {
            Ok(p) => p,
            Err(e) => {
                eprintln!("video: part at {at}: {e}");
                return;
            }
        };
        if !told {
            told = true;
            if s.write_all(begins(at, all).as_bytes()).await.is_err() {
                return;
            }
        }
        let before = at;
        // Handed on as it comes, so that a slow line does not keep the first frame.
        let why = loop {
            match data.chunk().await {
                Ok(Some(b)) => {
                    source.keep(at, &b, all);
                    // Waits here while ffmpeg has enough.
                    if s.write_all(&b).await.is_err() {
                        return;
                    }
                    at += b.len() as u64;
                }
                Ok(None) => break "empty".into(),
                Err(e) => break e.without_url().to_string(),
            }
        };
        if at >= all {
            return;
        }
        fails = if at > before { 0 } else { fails + 1 };
        if fails > 3 {
            eprintln!("video: part at {at}: {why}");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_request() {
        let h = |r: &str| format!("GET /abc HTTP/1.1\r\nHost: x\r\n{r}\r\n");
        assert_eq!(wanted(&h(""), "/abc"), Some(0));
        assert_eq!(wanted(&h("Range: bytes=77-\r\n"), "/abc"), Some(77));
        assert_eq!(wanted(&h("range: bytes=5-9\r\n"), "/abc"), Some(5));
        assert_eq!(wanted(&h(""), "/other"), None);
        assert_eq!(wanted("POST /abc HTTP/1.1\r\n", "/abc"), None);
    }

    /// Refuses `/old` from the second part on, as YouTube does now and then.
    #[tokio::test]
    async fn goes_on_with_a_new_address() {
        let file: Arc<Vec<u8>> = Arc::new((0..PART * 5 / 2).map(|i| (i % 251) as u8).collect());
        let door = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let base = format!("http://{}", door.local_addr().unwrap());
        let whole = file.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = door.accept().await {
                let whole = whole.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(s.read_u8().await.unwrap());
                    }
                    let head = String::from_utf8(head).unwrap();
                    let old = head.starts_with("GET /old");
                    let at = wanted(&head, if old { "/old" } else { "/new" }).unwrap() as usize;
                    if old && at > 0 {
                        let no = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        s.write_all(no).await.unwrap();
                        return;
                    }
                    let end = whole.len().min(at + PART as usize);
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {at}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        end - 1,
                        whole.len(),
                        end - at
                    );
                    s.write_all(head.as_bytes()).await.unwrap();
                    s.write_all(&whole[at..end]).await.unwrap();
                });
            }
        });
        let new = format!("{base}/new");
        let feed = Feed::start(format!("{base}/old"), Arc::new(move || Some(new.clone())))
            .await
            .unwrap();
        let got = reqwest::get(&feed.url).await.unwrap();
        assert_eq!(got.bytes().await.unwrap(), file.as_slice());
        // Again from within the beginning that was kept, and from behind it.
        for from in [1000, HEAD as usize + 5] {
            let web = reqwest::Client::new().get(&feed.url);
            let got = web.header(RANGE, format!("bytes={from}-")).send();
            let got = got.await.unwrap().bytes().await.unwrap();
            assert_eq!(got, file.as_slice()[from..]);
        }
    }
}
