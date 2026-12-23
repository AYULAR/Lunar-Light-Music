use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use symphonia::core::io::MediaSource;
use tokio::sync::Notify;

pub const CHUNK_SIZE: u64 = 512 * 1024; // 512 KiB per Range request
pub const MAX_IN_MEMORY_BYTES: u64 = 32 * 1024 * 1024; // 32 MiB cap for in-memory chunk buffers

pub struct CacheState {
    pub chunks: BTreeMap<u64, Vec<u8>>,
    pub total_len: Option<u64>,
    pub downloaded_bytes: u64,
    pub priority_chunk: Option<u64>,
    pub read_chunk: u64,
    pub next_seq_chunk: u64,
    pub finished_all: bool,
    pub error: Option<String>,
    pub cancelled: bool,
}

impl CacheState {
    pub fn new(total_len: Option<u64>) -> Self {
        Self {
            chunks: BTreeMap::new(),
            total_len,
            downloaded_bytes: 0,
            priority_chunk: None,
            read_chunk: 0,
            next_seq_chunk: 0,
            finished_all: false,
            error: None,
            cancelled: false,
        }
    }
}

pub struct ChunkedRangeCache {
    pub shared: Arc<(Mutex<CacheState>, Condvar)>,
    pub notify: Arc<Notify>,
}

impl ChunkedRangeCache {
    pub fn new(initial_total_len: Option<u64>) -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(CacheState::new(initial_total_len)),
                Condvar::new(),
            )),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn cancel(&self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.cancelled = true;
            state.chunks.clear();
            state.downloaded_bytes = 0;
            state.priority_chunk = None;
            cvar.notify_all();
        }
        self.notify.notify_one();
    }

    pub fn stats(&self) -> (u64, Option<u64>, Option<String>) {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap();
        (state.downloaded_bytes, state.total_len, state.error.clone())
    }

    /// Assembles the full downloaded audio bytes if all chunks finished without error.
    pub fn assemble_complete_bytes(&self) -> Option<Vec<u8>> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap();
        if !state.finished_all || state.error.is_some() || state.chunks.is_empty() {
            return None;
        }
        let num_chunks = if let Some(total) = state.total_len {
            if total == 0 {
                return None;
            }
            total.div_ceil(CHUNK_SIZE) as usize
        } else {
            state.chunks.len()
        };
        let mut out = Vec::with_capacity(state.total_len.unwrap_or(0) as usize);
        for idx in 0..num_chunks {
            let chunk = state.chunks.get(&(idx as u64))?;
            out.extend_from_slice(chunk);
        }
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    /// Blocks until chunk 0 is available, or an error/cancellation occurs.
    pub fn wait_for_initial_chunk(&self) -> Result<(), String> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap();
        loop {
            if state.cancelled {
                return Err("Playback cancelled".to_string());
            }
            if let Some(ref err) = state.error {
                return Err(err.clone());
            }
            if state.chunks.contains_key(&0) || state.finished_all {
                return Ok(());
            }
            let (guard, _) = cvar
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap();
            state = guard;
        }
    }
}

pub fn parse_content_range_total(val: &str) -> Option<u64> {
    let slash = val.rfind('/')?;
    let total_part = val[slash + 1..].trim();
    if total_part == "*" {
        return None;
    }
    total_part.parse::<u64>().ok()
}

fn next_missing_chunk(state: &CacheState) -> Option<u64> {
    if let Some(prio) = state.priority_chunk {
        if !state.chunks.contains_key(&prio) {
            return Some(prio);
        }
    }
    if let Some(len) = state.total_len {
        let total_chunks = len.div_ceil(CHUNK_SIZE);
        let start = state.read_chunk.min(total_chunks);
        // Scan forward from the active read cursor first so evicted chunks behind
        // playback are not infinitely re-downloaded for >32 MiB tracks.
        (start..total_chunks).find(|idx| !state.chunks.contains_key(idx))
    } else {
        // Total length unknown: advance sequentially past the highest fetched chunk.
        let mut idx = state.next_seq_chunk;
        while state.chunks.contains_key(&idx) {
            idx += 1;
        }
        Some(idx)
    }
}

pub async fn download_chunks_task(
    http: reqwest::Client,
    url: String,
    shared: Arc<(Mutex<CacheState>, Condvar)>,
    notify: Arc<Notify>,
) {
    let mut initial_403_retries: u32 = 0;

    loop {
        let (chunk_idx, total_len, cancelled) = {
            let (lock, _) = &*shared;
            let mut state = lock.lock().unwrap();
            if state.cancelled {
                break;
            }
            if let Some(prio) = state.priority_chunk {
                if state.chunks.contains_key(&prio) {
                    state.priority_chunk = None;
                }
            }
            let next = next_missing_chunk(&state);
            if next.is_none() && state.total_len.is_some() {
                state.finished_all = true;
                shared.1.notify_all();
                break;
            }
            (next.unwrap_or(0), state.total_len, state.cancelled)
        };

        if cancelled {
            break;
        }

        let start = chunk_idx * CHUNK_SIZE;
        if let Some(total) = total_len {
            if start >= total {
                let (lock, cvar) = &*shared;
                let mut state = lock.lock().unwrap();
                state.finished_all = true;
                cvar.notify_all();
                break;
            }
        }

        let end = match total_len {
            Some(total) => (start + CHUNK_SIZE - 1).min(total - 1),
            None => start + CHUNK_SIZE - 1,
        };
        let range_hdr = format!("bytes={}-{}", start, end);

        let resp = match http.get(&url).header(RANGE, &range_hdr).send().await {
            Ok(r) => r,
            Err(e) => {
                let (lock, cvar) = &*shared;
                let mut state = lock.lock().unwrap();
                state.error = Some(format!("HTTP request error: {}", e));
                cvar.notify_all();
                break;
            }
        };

        let status = resp.status();
        if status.as_u16() == 403 && chunk_idx == 0 && initial_403_retries < 8 {
            initial_403_retries += 1;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                _ = notify.notified() => {}
            }
            continue;
        }
        if status.as_u16() == 416 && chunk_idx > 0 {
            let (lock, cvar) = &*shared;
            let mut state = lock.lock().unwrap();
            state.finished_all = true;
            cvar.notify_all();
            break;
        }
        if status.as_u16() != 200 && status.as_u16() != 206 {
            let (lock, cvar) = &*shared;
            let mut state = lock.lock().unwrap();
            state.error = Some(format!("HTTP error {} at offset {}", status, start));
            cvar.notify_all();
            break;
        }

        let mut parsed_total = total_len;
        if parsed_total.is_none() {
            if let Some(cr) = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
            {
                parsed_total = parse_content_range_total(cr);
            } else if status.as_u16() == 200 {
                parsed_total = resp
                    .headers()
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok());
            }
        }

        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                let (lock, cvar) = &*shared;
                let mut state = lock.lock().unwrap();
                state.error = Some(format!("HTTP body read error: {}", e));
                cvar.notify_all();
                break;
            }
        };

        let (lock, cvar) = &*shared;
        let mut state = lock.lock().unwrap();
        if state.cancelled {
            break;
        }
        if let Some(t) = parsed_total {
            state.total_len = Some(t);
        }

        if status.as_u16() == 200 {
            // Server ignored Range and returned the full body. Split into CHUNK_SIZE chunks.
            let slice = bytes.as_ref();
            let mut offset = 0usize;
            let mut idx = 0u64;
            while offset < slice.len() {
                let take = (slice.len() - offset).min(CHUNK_SIZE as usize);
                if !state.chunks.contains_key(&idx) {
                    state.downloaded_bytes += take as u64;
                    state
                        .chunks
                        .insert(idx, slice[offset..offset + take].to_vec());
                }
                offset += take;
                idx += 1;
            }
            if state.total_len.is_none() {
                state.total_len = Some(slice.len() as u64);
            }
            state.finished_all = true;
            state.priority_chunk = None;
            cvar.notify_all();
            break;
        } else {
            let chunk_vec = bytes.to_vec();
            let chunk_len = chunk_vec.len() as u64;
            if !state.chunks.contains_key(&chunk_idx) {
                state.downloaded_bytes += chunk_len;
                state.chunks.insert(chunk_idx, chunk_vec);
            }
            if chunk_idx >= state.next_seq_chunk {
                state.next_seq_chunk = chunk_idx + 1;
            }
            if state.total_len.is_none() && chunk_len < CHUNK_SIZE {
                state.total_len = Some(chunk_idx * CHUNK_SIZE + chunk_len);
                state.finished_all = true;
            }
            // Keep in-memory buffers bounded for very long tracks/videos.
            while state.downloaded_bytes > MAX_IN_MEMORY_BYTES && state.chunks.len() > 2 {
                let prio = state.priority_chunk;
                let victim = state
                    .chunks
                    .keys()
                    .copied()
                    .filter(|&k| k != chunk_idx && Some(k) != prio)
                    .max_by_key(|&k| k.abs_diff(chunk_idx));
                if let Some(v) = victim {
                    if let Some(removed) = state.chunks.remove(&v) {
                        state.downloaded_bytes =
                            state.downloaded_bytes.saturating_sub(removed.len() as u64);
                    }
                } else {
                    break;
                }
            }
            if state.priority_chunk == Some(chunk_idx) {
                state.priority_chunk = None;
            }
            if let Some(total) = state.total_len {
                let total_chunks = total.div_ceil(CHUNK_SIZE);
                if state.chunks.len() as u64 >= total_chunks {
                    state.finished_all = true;
                }
            }
            cvar.notify_all();
        }
    }
}

pub struct ChunkedMediaSource {
    shared: Arc<(Mutex<CacheState>, Condvar)>,
    notify: Arc<Notify>,
    pos: u64,
}

impl ChunkedMediaSource {
    pub fn new(shared: Arc<(Mutex<CacheState>, Condvar)>, notify: Arc<Notify>) -> Self {
        Self {
            shared,
            notify,
            pos: 0,
        }
    }
}

impl Read for ChunkedMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap();
        loop {
            if state.cancelled {
                return Ok(0);
            }
            if let Some(ref err) = state.error {
                return Err(io::Error::other(err.clone()));
            }
            if let Some(total) = state.total_len {
                if self.pos >= total {
                    return Ok(0);
                }
            }

            let chunk_idx = self.pos / CHUNK_SIZE;
            let within = (self.pos % CHUNK_SIZE) as usize;
            state.read_chunk = chunk_idx;

            if let Some(chunk) = state.chunks.get(&chunk_idx) {
                if within < chunk.len() {
                    let avail = chunk.len() - within;
                    let to_copy = avail.min(buf.len());
                    buf[..to_copy].copy_from_slice(&chunk[within..within + to_copy]);
                    self.pos += to_copy as u64;
                    return Ok(to_copy);
                }
                if state.finished_all || (chunk.len() as u64) < CHUNK_SIZE {
                    return Ok(0);
                }
            } else if state.finished_all {
                return Ok(0);
            }

            state.priority_chunk = Some(chunk_idx);
            self.notify.notify_one();

            let (guard, _) = cvar
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap();
            state = guard;
        }
    }
}

impl Seek for ChunkedMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap();
        let new_pos: i64 = match pos {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::Current(offset) => self.pos as i64 + offset,
            SeekFrom::End(offset) => {
                if let Some(total) = state.total_len {
                    total as i64 + offset
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "total length unknown",
                    ));
                }
            }
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "negative seek position",
            ));
        }
        let mut target = new_pos as u64;
        if let Some(total) = state.total_len {
            target = target.min(total);
        }
        self.pos = target;
        Ok(self.pos)
    }
}

impl MediaSource for ChunkedMediaSource {
    fn is_seekable(&self) -> bool {
        self.byte_len().is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().total_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_releases_in_memory_chunks() {
        let cache = ChunkedRangeCache::new(Some(CHUNK_SIZE * 2));
        {
            let (lock, _) = &*cache.shared;
            let mut state = lock.lock().unwrap();
            state.chunks.insert(0, vec![0xAA; 1024]);
            state.chunks.insert(1, vec![0xBB; 1024]);
            state.downloaded_bytes = 2048;
        }
        cache.cancel();
        let (lock, _) = &*cache.shared;
        let state = lock.lock().unwrap();
        assert!(state.cancelled);
        assert!(state.chunks.is_empty());
        assert_eq!(state.downloaded_bytes, 0);
    }

    #[test]
    fn parse_content_range_extracts_total() {
        assert_eq!(
            parse_content_range_total("bytes 0-524287/3842100"),
            Some(3842100)
        );
        assert_eq!(parse_content_range_total("bytes 0-10/*"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
    }

    #[test]
    fn chunked_source_reads_and_seeks_across_chunks() {
        let cache = ChunkedRangeCache::new(Some(CHUNK_SIZE + 10));
        {
            let (lock, _) = &*cache.shared;
            let mut state = lock.lock().unwrap();
            state.chunks.insert(0, vec![0xAA; CHUNK_SIZE as usize]);
            state.chunks.insert(1, vec![0xBB; 10]);
            state.finished_all = true;
        }

        let mut src = ChunkedMediaSource::new(Arc::clone(&cache.shared), Arc::clone(&cache.notify));
        assert!(src.is_seekable());
        assert_eq!(src.byte_len(), Some(CHUNK_SIZE + 10));

        // Seek near end of chunk 0 and read across boundary into chunk 1
        let pos = src.seek(SeekFrom::Start(CHUNK_SIZE - 4)).unwrap();
        assert_eq!(pos, CHUNK_SIZE - 4);

        let mut buf = [0u8; 8];
        let n1 = src.read(&mut buf[..4]).unwrap();
        assert_eq!(n1, 4);
        assert_eq!(&buf[..4], &[0xAA; 4]);

        let n2 = src.read(&mut buf[4..8]).unwrap();
        assert_eq!(n2, 4);
        assert_eq!(&buf[4..8], &[0xBB; 4]);

        // Seek from end
        let end_pos = src.seek(SeekFrom::End(-2)).unwrap();
        assert_eq!(end_pos, CHUNK_SIZE + 8);
        let mut tail = [0u8; 4];
        let n3 = src.read(&mut tail).unwrap();
        assert_eq!(n3, 2);
        assert_eq!(&tail[..2], &[0xBB; 2]);
    }

    #[test]
    fn next_missing_chunk_skips_evicted_chunks_behind_read_cursor() {
        let mut state = CacheState::new(Some(CHUNK_SIZE * 5));
        state.chunks.insert(2, vec![0; 4]);
        state.chunks.insert(3, vec![0; 4]);
        state.read_chunk = 2;
        assert_eq!(next_missing_chunk(&state), Some(4));

        state.chunks.insert(4, vec![0; 4]);
        assert_eq!(next_missing_chunk(&state), None);

        // Explicit priority_chunk behind read_chunk is still fetched.
        state.priority_chunk = Some(0);
        assert_eq!(next_missing_chunk(&state), Some(0));
    }

    #[test]
    fn next_missing_chunk_advances_sequentially_when_total_len_unknown() {
        let mut state = CacheState::new(None);
        assert_eq!(next_missing_chunk(&state), Some(0));
        state.chunks.insert(0, vec![0; CHUNK_SIZE as usize]);
        state.next_seq_chunk = 1;
        assert_eq!(next_missing_chunk(&state), Some(1));
    }
}
