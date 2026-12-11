use chrono::Utc;
use futures_util::StreamExt;
use nova_core::{
    sanitize_filename, AppSettings, DownloadItem, DownloadStatus, PostDownloadAction, SegmentInfo,
    SegmentState, SqliteStore,
};
use sha2::{Digest, Sha256};
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_RANGE, COOKIE, RANGE, REFERER, USER_AGENT,
};
use reqwest::Client;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;

const DEFAULT_CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const WRITE_BUFFER_SIZE: usize = 2 * 1024 * 1024; // 2 MB buffered lock-free I/O for 1 Gbps+ throughput

pub struct DownloadManager {
    items: Arc<RwLock<Vec<DownloadItem>>>,
    settings: Arc<RwLock<AppSettings>>,
    store: Arc<SqliteStore>,
    tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
    client: Client,
    shutdown_flag: Arc<AtomicBool>,
}

impl DownloadManager {
    pub fn new(store: Arc<SqliteStore>) -> Result<Arc<Self>, String> {
        let initial_items = store.load_downloads();
        let initial_settings = store.load_settings();
        let client = build_http_client(&initial_settings)?;

        let manager = Arc::new(Self {
            items: Arc::new(RwLock::new(initial_items)),
            settings: Arc::new(RwLock::new(initial_settings)),
            store,
            tokens: Arc::new(Mutex::new(HashMap::new())),
            client,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
        });

        Ok(manager)
    }

    pub async fn list_downloads(&self) -> (Vec<DownloadItem>, f64) {
        let items = self.items.read().await;
        let total_speed = items
            .iter()
            .filter(|i| i.status == DownloadStatus::Downloading)
            .map(|i| i.speed_bps)
            .sum();
        (items.clone(), total_speed)
    }

    pub async fn active_count(&self) -> usize {
        let items = self.items.read().await;
        items.iter().filter(|i| i.status.is_active()).count()
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.read().await.clone()
    }

    pub async fn update_settings(self: &Arc<Self>, new_settings: AppSettings) -> Result<(), String> {
        self.store.save_settings(&new_settings)?;
        *self.settings.write().await = new_settings;
        self.schedule_queue().await;
        Ok(())
    }

    pub async fn enqueue(
        self: &Arc<Self>,
        url: String,
        file_name: Option<String>,
        destination_dir: Option<String>,
        connections: Option<u8>,
        auto_start: bool,
        referrer: Option<String>,
        cookies: Option<String>,
    ) -> Result<DownloadItem, String> {
        let settings = self.settings.read().await.clone();
        let dest = destination_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(settings.download_dir);
        let _ = std::fs::create_dir_all(&dest);

        let conns = connections.unwrap_or(settings.default_connections).clamp(1, 32);
        let mut item = DownloadItem::new(url, file_name, dest, conns, referrer, cookies);
        if !auto_start {
            item.status = DownloadStatus::Paused;
        }

        self.store.upsert_download(&item)?;
        {
            let mut guard = self.items.write().await;
            guard.insert(0, item.clone());
        }

        if auto_start {
            self.schedule_queue().await;
        }

        Ok(item)
    }

    pub async fn enqueue_batch(
        self: &Arc<Self>,
        urls: Vec<String>,
        destination_dir: Option<String>,
        connections: Option<u8>,
        auto_start: bool,
    ) -> Result<usize, String> {
        let settings = self.settings.read().await.clone();
        let dest = destination_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(settings.download_dir);
        let _ = std::fs::create_dir_all(&dest);
        let conns = connections.unwrap_or(settings.default_connections).clamp(1, 32);

        let mut added = 0usize;
        {
            let mut guard = self.items.write().await;
            for raw in urls {
                let u = raw.trim().to_string();
                if u.is_empty() || (!u.starts_with("http://") && !u.starts_with("https://")) {
                    continue;
                }
                let already_queued_or_active = guard.iter().any(|existing| {
                    existing.url == u && existing.status.is_active()
                        || (existing.url == u && existing.status == DownloadStatus::Queued)
                });
                if already_queued_or_active {
                    continue;
                }

                let mut item = DownloadItem::new(u, None, dest.clone(), conns, None, None);
                if !auto_start {
                    item.status = DownloadStatus::Paused;
                }
                let _ = self.store.upsert_download(&item);
                guard.insert(0, item);
                added += 1;
            }
        }

        if auto_start && added > 0 {
            self.schedule_queue().await;
        }

        Ok(added)
    }

    pub async fn pause(self: &Arc<Self>, id: &str) {
        if let Some(tok) = self.tokens.lock().await.remove(id) {
            tok.cancel();
        }
        let mut guard = self.items.write().await;
        if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
            if matches!(
                item.status,
                DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
            ) {
                item.status = DownloadStatus::Paused;
                item.speed_bps = 0.0;
                item.eta_seconds = None;
                let _ = self.store.upsert_download(item);
            }
        }
        drop(guard);
        self.schedule_queue().await;
    }

    pub async fn resume(self: &Arc<Self>, id: &str) {
        {
            let mut guard = self.items.write().await;
            if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
                if matches!(
                    item.status,
                    DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                ) {
                    item.status = DownloadStatus::Queued;
                    item.error_message = None;
                    let _ = self.store.upsert_download(item);
                }
            }
        }
        self.schedule_queue().await;
    }

    pub async fn cancel(self: &Arc<Self>, id: &str) {
        if let Some(tok) = self.tokens.lock().await.remove(id) {
            tok.cancel();
        }
        let mut guard = self.items.write().await;
        if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
            item.status = DownloadStatus::Cancelled;
            item.speed_bps = 0.0;
            item.eta_seconds = None;
            cleanup_part_files(&item.part_path());
            let _ = self.store.upsert_download(item);
        }
        drop(guard);
        self.schedule_queue().await;
    }

    pub async fn remove(self: &Arc<Self>, id: &str, delete_file: bool) {
        if let Some(tok) = self.tokens.lock().await.remove(id) {
            tok.cancel();
        }
        let mut guard = self.items.write().await;
        if let Some(pos) = guard.iter().position(|i| i.id == id) {
            let item = guard.remove(pos);
            cleanup_part_files(&item.part_path());
            if delete_file {
                let _ = std::fs::remove_file(item.full_path());
            }
            let _ = self.store.delete_download(&item.id);
        }
        drop(guard);
        self.schedule_queue().await;
    }

    pub async fn pause_all(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let guard = self.items.read().await;
            guard
                .iter()
                .filter(|i| {
                    matches!(
                        i.status,
                        DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
                    )
                })
                .map(|i| i.id.clone())
                .collect()
        };
        for id in ids {
            if let Some(tok) = self.tokens.lock().await.remove(&id) {
                tok.cancel();
            }
        }
        let mut guard = self.items.write().await;
        for item in guard.iter_mut() {
            if matches!(
                item.status,
                DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
            ) {
                item.status = DownloadStatus::Paused;
                item.speed_bps = 0.0;
                item.eta_seconds = None;
                let _ = self.store.upsert_download(item);
            }
        }
    }

    pub async fn resume_all(self: &Arc<Self>) {
        {
            let mut guard = self.items.write().await;
            for item in guard.iter_mut() {
                if matches!(item.status, DownloadStatus::Paused | DownloadStatus::Failed) {
                    item.status = DownloadStatus::Queued;
                    item.error_message = None;
                    let _ = self.store.upsert_download(item);
                }
            }
        }
        self.schedule_queue().await;
    }

    pub async fn remove_all(&self, delete_file: bool) {
        {
            let mut tokens = self.tokens.lock().await;
            for (_, tok) in tokens.drain() {
                tok.cancel();
            }
        }
        let removed_items: Vec<DownloadItem> = {
            let mut guard = self.items.write().await;
            std::mem::take(&mut *guard)
        };
        for item in removed_items {
            let _ = self.store.delete_download(&item.id);
            cleanup_part_files(&item.part_path());
            if delete_file {
                let _ = std::fs::remove_file(item.full_path());
            }
        }
    }

    pub async fn clear_completed(&self) {
        let mut guard = self.items.write().await;
        let to_remove: Vec<String> = guard
            .iter()
            .filter(|i| matches!(i.status, DownloadStatus::Completed | DownloadStatus::Cancelled))
            .map(|i| i.id.clone())
            .collect();
        guard.retain(|i| !matches!(i.status, DownloadStatus::Completed | DownloadStatus::Cancelled));
        for id in to_remove {
            let _ = self.store.delete_download(&id);
        }
    }

    pub async fn refresh_url(self: &Arc<Self>, id: &str, new_url: String) -> Result<(), String> {
        let trimmed = new_url.trim().to_string();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Err("Geçerli bir http/https adresi girin".to_string());
        }
        if let Some(tok) = self.tokens.lock().await.remove(id) {
            tok.cancel();
        }
        {
            let mut guard = self.items.write().await;
            let Some(item) = guard.iter_mut().find(|i| i.id == id) else {
                return Err("İndirme bulunamadı".to_string());
            };
            item.url = trimmed;
            item.final_url = None;
            item.error_message = None;
            item.status = DownloadStatus::Queued;
            let _ = self.store.upsert_download(item);
        }
        self.schedule_queue().await;
        Ok(())
    }

    pub async fn compute_sha256(&self, id: &str) -> Result<String, String> {
        let path = {
            let guard = self.items.read().await;
            let Some(item) = guard.iter().find(|i| i.id == id) else {
                return Err("İndirme bulunamadı".to_string());
            };
            item.full_path()
        };
        if !path.exists() {
            return Err("Dosya diskte bulunamadı".to_string());
        }
        tokio::task::spawn_blocking(move || -> Result<String, String> {
            let mut f = std::fs::File::open(&path).map_err(|e| format!("Dosya açılamadı: {e}"))?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 4 * 1024 * 1024];
            loop {
                let n = f.read(&mut buf).map_err(|e| format!("Okuma hatası: {e}"))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            let digest = hasher.finalize();
            let mut hex = String::with_capacity(digest.len() * 2);
            for b in digest {
                hex.push_str(&format!("{:02x}", b));
            }
            Ok(hex)
        })
        .await
        .map_err(|e| format!("Hash görevi hatası: {e}"))?
    }

    pub async fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        let mut tokens = self.tokens.lock().await;
        for (_, tok) in tokens.drain() {
            tok.cancel();
        }
        let mut guard = self.items.write().await;
        for item in guard.iter_mut() {
            if item.status.is_active() {
                item.status = DownloadStatus::Paused;
                item.speed_bps = 0.0;
                let _ = self.store.upsert_download(item);
            }
        }
    }

    pub fn schedule_queue<'a>(
        self: &'a Arc<Self>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            if self.shutdown_flag.load(Ordering::SeqCst) {
                return;
            }
            let max_concurrent = self.settings.read().await.max_concurrent_downloads.max(1) as usize;

            let to_start: Vec<String> = {
                let mut guard = self.items.write().await;
                let active = guard.iter().filter(|i| i.status.is_active()).count();
                let available = max_concurrent.saturating_sub(active);
                let mut picked = Vec::new();
                if available > 0 {
                    for item in guard.iter_mut().rev() {
                        if item.status == DownloadStatus::Queued {
                            item.status = DownloadStatus::Probing;
                            item.error_message = None;
                            let _ = self.store.upsert_download(item);
                            picked.push(item.id.clone());
                            if picked.len() >= available {
                                break;
                            }
                        }
                    }
                }
                picked
            };

            for id in to_start {
                let mgr = Arc::clone(self);
                tokio::spawn(async move {
                    mgr.run_download_task(id).await;
                });
            }
        })
    }

    async fn run_download_task(self: Arc<Self>, id: String) {
        let token = CancellationToken::new();
        self.tokens.lock().await.insert(id.clone(), token.clone());

        let snapshot = {
            let guard = self.items.read().await;
            guard.iter().find(|i| i.id == id).cloned()
        };

        let Some(mut item) = snapshot else {
            self.tokens.lock().await.remove(&id);
            return;
        };

        let settings_snap = self.settings.read().await.clone();
        let client = build_http_client(&settings_snap).unwrap_or_else(|_| self.client.clone());
        let dl_client = build_download_client(&settings_snap).unwrap_or_else(|_| client.clone());
        let max_retries = settings_snap.max_retries;
        let speed_limit_bps = settings_snap.speed_limit_kbps.saturating_mul(1024);

        // 1. Resolve hoster landing pages (FuckingFast, Gofile, Pixeldrain, MediaFire, Buzzheavier)
        let resolved_url = match resolve_hoster_url(&client, &item.url, &token).await {
            Ok(u) => u,
            Err(err) => {
                if !token.is_cancelled() {
                    self.mark_failed(&id, err).await;
                }
                self.tokens.lock().await.remove(&id);
                self.schedule_queue().await;
                return;
            }
        };
        if resolved_url != item.url {
            item.final_url = Some(resolved_url.clone());
        }
        let mut probe_item = item.clone();
        probe_item.url = resolved_url;

        // 2. Probe URL
        let probe = match probe_url(&client, &probe_item, &token).await {
            Ok(p) => p,
            Err(err) => {
                if !token.is_cancelled() {
                    self.mark_failed(&id, err).await;
                }
                self.tokens.lock().await.remove(&id);
                self.schedule_queue().await;
                return;
            }
        };

        if token.is_cancelled() {
            self.tokens.lock().await.remove(&id);
            return;
        }

        item.final_url = Some(probe.final_url.clone());
        item.supports_ranges = probe.supports_ranges;
        if let Some(total) = probe.total_bytes {
            item.total_bytes = Some(total);
        }
        if let Some(suggested_name) = probe.file_name {
            if item.downloaded_bytes == 0 {
                item.file_name = sanitize_filename(&suggested_name);
            }
        }

        let use_multi = item.supports_ranges
            && item.total_bytes.unwrap_or(0) >= 512 * 1024
            && item.connections > 1;

        if use_multi {
            let total = item.total_bytes.unwrap();
            let same_total = !item.segments.is_empty()
                && item.segments.last().map(|s| s.end + 1).unwrap_or(0) == total;
            if !same_total {
                item.segments = build_segments(total, item.connections);
                item.downloaded_bytes = 0;
            }
        } else {
            let total = item.total_bytes.unwrap_or(0);
            item.segments = vec![SegmentInfo {
                index: 0,
                start: 0,
                end: total.saturating_sub(1),
                downloaded: item.downloaded_bytes,
                speed_bps: 0.0,
                state: SegmentState::Pending,
            }];
        }

        item.status = DownloadStatus::Downloading;
        {
            let mut guard = self.items.write().await;
            if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                *target = item.clone();
                let _ = self.store.upsert_download(target);
            }
        }

        let _ = std::fs::create_dir_all(&item.destination_dir);
        let part_path = item.part_path();
        let single_file: Option<Arc<std::sync::Mutex<std::fs::File>>> = if !use_multi {
            match OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
            {
                Ok(f) => Some(Arc::new(std::sync::Mutex::new(f))),
                Err(e) => {
                    self.mark_failed(&id, format!("Dosya oluşturulamadı: {e}"))
                        .await;
                    self.tokens.lock().await.remove(&id);
                    self.schedule_queue().await;
                    return;
                }
            }
        } else {
            None
        };

        let tls_connector: Option<Arc<tokio_native_tls::TlsConnector>> =
            if settings_snap.proxy_url.trim().is_empty() {
                native_tls::TlsConnector::new()
                    .ok()
                    .map(|c| Arc::new(tokio_native_tls::TlsConnector::from(c)))
            } else {
                None
            };
        let effective_ua = if settings_snap.custom_user_agent.trim().is_empty() {
            DEFAULT_CHROME_UA.to_string()
        } else {
            settings_snap.custom_user_agent.trim().to_string()
        };

        let target_url = item.final_url.clone().unwrap_or_else(|| item.url.clone());
        let downloaded_counters: Vec<Arc<AtomicU64>> = item
            .segments
            .iter()
            .map(|s| Arc::new(AtomicU64::new(s.downloaded)))
            .collect();
        let seg_states: Vec<Arc<std::sync::Mutex<SegmentState>>> = item
            .segments
            .iter()
            .map(|s| Arc::new(std::sync::Mutex::new(s.state)))
            .collect();

        let monitor_stop = Arc::new(AtomicBool::new(false));
        let monitor_mgr = Arc::clone(&self);
        let monitor_id = id.clone();
        let monitor_counters = downloaded_counters.clone();
        let monitor_states = seg_states.clone();
        let monitor_flag = monitor_stop.clone();
        let monitor_token = token.clone();
        let total_opt = item.total_bytes;

        let monitor_handle = tokio::spawn(async move {
            let mut last_total: u64 = monitor_counters
                .iter()
                .map(|c| c.load(Ordering::Relaxed))
                .sum();
            let mut last_seg_bytes: Vec<u64> = monitor_counters
                .iter()
                .map(|c| c.load(Ordering::Relaxed))
                .collect();
            let mut last_tick = Instant::now();
            let mut last_save = Instant::now();
            let mut smooth_speed = 0.0f64;

            while !monitor_flag.load(Ordering::Relaxed) && !monitor_token.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(350)).await;
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
                last_tick = now;

                let mut current_total = 0u64;
                let mut seg_speeds = vec![0.0f64; monitor_counters.len()];
                for (idx, ctr) in monitor_counters.iter().enumerate() {
                    let v = ctr.load(Ordering::Relaxed);
                    current_total += v;
                    let dv = v.saturating_sub(last_seg_bytes[idx]);
                    seg_speeds[idx] = dv as f64 / dt;
                    last_seg_bytes[idx] = v;
                }

                let delta = current_total.saturating_sub(last_total);
                last_total = current_total;
                let instant_speed = delta as f64 / dt;
                smooth_speed = if smooth_speed <= 1.0 {
                    instant_speed
                } else {
                    smooth_speed * 0.65 + instant_speed * 0.35
                };

                let eta = total_opt.and_then(|t| {
                    if smooth_speed > 10.0 && t > current_total {
                        Some(((t - current_total) as f64 / smooth_speed) as u64)
                    } else {
                        None
                    }
                });

                let should_save = now.duration_since(last_save) >= Duration::from_secs(2);
                if should_save {
                    last_save = now;
                }

                let snapshot_to_save = {
                    let mut guard = monitor_mgr.items.write().await;
                    if let Some(target) = guard.iter_mut().find(|i| i.id == monitor_id) {
                        if target.status != DownloadStatus::Downloading {
                            break;
                        }
                        target.downloaded_bytes = current_total;
                        target.speed_bps = smooth_speed;
                        target.eta_seconds = eta;
                        for (idx, seg) in target.segments.iter_mut().enumerate() {
                            if let Some(ctr) = monitor_counters.get(idx) {
                                seg.downloaded = ctr.load(Ordering::Relaxed);
                            }
                            if let Some(spd) = seg_speeds.get(idx) {
                                seg.speed_bps = *spd;
                            }
                            if let Some(st) = monitor_states.get(idx) {
                                if let Ok(g) = st.lock() {
                                    seg.state = *g;
                                }
                            }
                        }
                        if should_save {
                            Some(target.clone())
                        } else {
                            None
                        }
                    } else {
                        break;
                    }
                };
                if let Some(snap) = snapshot_to_save {
                    let _ = monitor_mgr.store.upsert_download(&snap);
                }
            }
        });

        let seg_count = item.segments.len().max(1) as u64;
        let per_seg_limit = if speed_limit_bps > 0 {
            (speed_limit_bps / seg_count).max(16 * 1024)
        } else {
            0
        };

        let mut join_handles = Vec::new();
        if use_multi {
            for (idx, seg) in item.segments.iter().enumerate() {
                let seg_clone = seg.clone();
                if seg_clone.state == SegmentState::Completed {
                    continue;
                }
                let client = dl_client.clone();
                let tls_conn = tls_connector.clone();
                let ua_clone = effective_ua.clone();
                let url = target_url.clone();
                let referrer = item.referrer.clone();
                let cookies = item.cookies.clone();
                let seg_path = segment_part_path(&part_path, seg_clone.index);
                let ctr = Arc::clone(&downloaded_counters[idx]);
                let state_arc = Arc::clone(&seg_states[idx]);
                let tok = token.clone();

                join_handles.push(tokio::spawn(async move {
                    download_range_segment_with_retry(
                        client,
                        tls_conn,
                        ua_clone,
                        url,
                        referrer,
                        cookies,
                        seg_clone,
                        seg_path,
                        ctr,
                        state_arc,
                        tok,
                        max_retries,
                        per_seg_limit,
                    )
                    .await
                }));
            }
        } else {
            let client = dl_client.clone();
            let url = target_url.clone();
            let referrer = item.referrer.clone();
            let cookies = item.cookies.clone();
            let file_arc = single_file.clone().expect("single_file");
            let ctr = Arc::clone(&downloaded_counters[0]);
            let state_arc = Arc::clone(&seg_states[0]);
            let tok = token.clone();

            join_handles.push(tokio::spawn(async move {
                download_single_stream(
                    client,
                    url,
                    referrer,
                    cookies,
                    file_arc,
                    ctr,
                    state_arc,
                    tok,
                    per_seg_limit,
                )
                .await
            }));
        }

        let mut first_error: Option<String> = None;
        for h in join_handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                    token.cancel();
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(format!("Görev hatası: {e}"));
                    }
                    token.cancel();
                }
            }
        }

        monitor_stop.store(true, Ordering::SeqCst);
        let _ = monitor_handle.await;
        drop(single_file);

        let final_downloaded: u64 = downloaded_counters
            .iter()
            .map(|c| c.load(Ordering::Relaxed))
            .sum();

        if let Some(err) = first_error {
            if !self.shutdown_flag.load(Ordering::SeqCst) {
                let mut guard = self.items.write().await;
                if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                    if target.status == DownloadStatus::Downloading {
                        target.downloaded_bytes = final_downloaded;
                        target.status = DownloadStatus::Failed;
                        target.speed_bps = 0.0;
                        target.eta_seconds = None;
                        target.error_message = Some(err);
                        let _ = self.store.upsert_download(target);
                    }
                }
            }
        } else if token.is_cancelled() {
            let mut guard = self.items.write().await;
            if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                target.downloaded_bytes = final_downloaded;
                for (idx, seg) in target.segments.iter_mut().enumerate() {
                    seg.downloaded = downloaded_counters[idx].load(Ordering::Relaxed);
                    seg.speed_bps = 0.0;
                }
                let _ = self.store.upsert_download(target);
            }
        } else {
            let final_dest = unique_destination_path(&item.destination_dir, &item.file_name);
            let rename_res = if use_multi {
                let p = part_path.clone();
                let d = final_dest.clone();
                let n_segs = item.segments.len();
                tokio::task::spawn_blocking(move || merge_segment_files(&p, n_segs, &d))
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::new(std::io::ErrorKind::Other, format!("{e}"))))
            } else {
                std::fs::rename(&part_path, &final_dest)
            };
            let mut guard = self.items.write().await;
            if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                match rename_res {
                    Ok(()) => {
                        if let Some(name) = final_dest.file_name().and_then(|n| n.to_str()) {
                            target.file_name = name.to_string();
                        }
                        target.downloaded_bytes = final_downloaded;
                        if target.total_bytes.is_none() {
                            target.total_bytes = Some(final_downloaded);
                        }
                        target.status = DownloadStatus::Completed;
                        target.speed_bps = 0.0;
                        target.eta_seconds = None;
                        target.completed_at = Some(Utc::now());
                        for (idx, seg) in target.segments.iter_mut().enumerate() {
                            seg.downloaded = downloaded_counters[idx].load(Ordering::Relaxed);
                            seg.speed_bps = 0.0;
                            seg.state = SegmentState::Completed;
                        }
                    }
                    Err(e) => {
                        target.status = DownloadStatus::Failed;
                        target.error_message = Some(format!("Dosya yeniden adlandırılamadı: {e}"));
                    }
                }
                let _ = self.store.upsert_download(target);
            }
        }

        self.tokens.lock().await.remove(&id);
        self.schedule_queue().await;

        if !self.shutdown_flag.load(Ordering::SeqCst) {
            let remaining_active_or_queued = {
                let guard = self.items.read().await;
                guard
                    .iter()
                    .any(|i| i.status.is_active() || i.status == DownloadStatus::Queued)
            };
            if !remaining_active_or_queued {
                let action = self.settings.read().await.post_download_action;
                #[cfg(windows)]
                match action {
                    PostDownloadAction::None => {}
                    PostDownloadAction::Shutdown => {
                        let _ = std::process::Command::new("shutdown")
                            .args(["/s", "/t", "30", "/c", "NOVA Download Manager: Tüm indirmeler tamamlandı."])
                            .spawn();
                    }
                    PostDownloadAction::Sleep => {
                        let _ = std::process::Command::new("rundll32.exe")
                            .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                            .spawn();
                    }
                }
                #[cfg(not(windows))]
                let _ = action;
            }
        }
    }

    async fn mark_failed(&self, id: &str, err: String) {
        let mut guard = self.items.write().await;
        if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
            target.status = DownloadStatus::Failed;
            target.speed_bps = 0.0;
            target.eta_seconds = None;
            target.error_message = Some(err);
            let _ = self.store.upsert_download(target);
        }
    }
}

fn build_http_client(settings: &AppSettings) -> Result<Client, String> {
    let mut default_headers = HeaderMap::new();
    let ua = if settings.custom_user_agent.trim().is_empty() {
        DEFAULT_CHROME_UA
    } else {
        settings.custom_user_agent.trim()
    };
    if let Ok(v) = HeaderValue::from_str(ua) {
        default_headers.insert(USER_AGENT, v);
    }

    let mut builder = Client::builder()
        .default_headers(default_headers)
        .connect_timeout(Duration::from_secs(20))
        .tcp_nodelay(true)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(32);

    if !settings.proxy_url.trim().is_empty() {
        if let Ok(proxy) = reqwest::Proxy::all(settings.proxy_url.trim()) {
            builder = builder.proxy(proxy);
        }
    }

    builder.build().map_err(|e| format!("HTTP istemci hatası: {e}"))
}

fn build_download_client(settings: &AppSettings) -> Result<Client, String> {
    let mut default_headers = HeaderMap::new();
    let ua = if settings.custom_user_agent.trim().is_empty() {
        DEFAULT_CHROME_UA
    } else {
        settings.custom_user_agent.trim()
    };
    if let Ok(v) = HeaderValue::from_str(ua) {
        default_headers.insert(USER_AGENT, v);
    }

    // HTTP/1.1 forces one independent TCP connection per parallel Range segment
    // instead of multiplexing all segments onto a single HTTP/2 socket.
    let mut builder = Client::builder()
        .default_headers(default_headers)
        .http1_only()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .connect_timeout(Duration::from_secs(20))
        .tcp_nodelay(true)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(64);

    if !settings.proxy_url.trim().is_empty() {
        if let Ok(proxy) = reqwest::Proxy::all(settings.proxy_url.trim()) {
            builder = builder.proxy(proxy);
        }
    }

    builder.build().map_err(|e| format!("İndirme HTTP istemci hatası: {e}"))
}

async fn resolve_hoster_url(
    client: &Client,
    raw_url: &str,
    token: &CancellationToken,
) -> Result<String, String> {
    let Ok(mut parsed) = url::Url::parse(raw_url) else {
        return Ok(raw_url.to_string());
    };
    parsed.set_fragment(None);
    let clean_url = parsed.to_string();
    let lower = clean_url.to_ascii_lowercase();

    // Pixeldrain direct API rewrite
    if lower.contains("pixeldrain.com/u/") {
        if let Some(id) = parsed.path_segments().and_then(|mut s| s.nth(1)) {
            if !id.is_empty() {
                return Ok(format!("https://pixeldrain.com/api/file/{id}?download"));
            }
        }
    }

    // Gofile API resolution
    if lower.contains("gofile.io/d/") {
        if let Some(content_id) = parsed.path_segments().and_then(|mut s| s.nth(1)) {
            if !content_id.is_empty() {
                let acc_resp = tokio::select! {
                    _ = token.cancelled() => return Err("İptal edildi".to_string()),
                    r = client.post("https://api.gofile.io/accounts").send() => r.map_err(|e| format!("Gofile bağlantı hatası: {e}"))?,
                };
                if let Ok(acc_text) = acc_resp.text().await {
                    if let Ok(acc_json) = serde_json::from_str::<serde_json::Value>(&acc_text) {
                    if let Some(api_token) = acc_json.pointer("/data/token").and_then(|v| v.as_str()) {
                        let api_url = format!("https://api.gofile.io/contents/{content_id}?wt=4fd6sg89d7s6");
                        let c_resp = tokio::select! {
                            _ = token.cancelled() => return Err("İptal edildi".to_string()),
                            r = client.get(&api_url).bearer_auth(api_token).send() => r.map_err(|e| format!("Gofile içerik hatası: {e}"))?,
                        };
                        if let Ok(c_text) = c_resp.text().await {
                            if let Ok(c_json) = serde_json::from_str::<serde_json::Value>(&c_text) {
                            if let Some(children) = c_json.pointer("/data/children").and_then(|v| v.as_object()) {
                                for child in children.values() {
                                    if let Some(link) = child.get("link").and_then(|v| v.as_str()) {
                                        return Ok(link.to_string());
                                    }
                                }
                            }
                        }
                        }
                    }
                }
                }
            }
        }
    }

    // FuckingFast landing page -> direct /dl/ URL
    if lower.contains("fuckingfast.co/") && !lower.contains("/dl/") {
        let resp = tokio::select! {
            _ = token.cancelled() => return Err("İptal edildi".to_string()),
            r = client
                .get(&clean_url)
                .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .header(REFERER, "https://paste.fitgirl-repacks.site/")
                .send() => r.map_err(|e| format!("FuckingFast bağlantı hatası: {e}"))?,
        };
        if resp.status().as_u16() == 403 {
            return Err("FuckingFast 403 koruması (tarayıcıda açıp indirmeyi deneyin)".to_string());
        }
        if !resp.status().is_success() {
            return Err(format!("FuckingFast HTTP {}", resp.status().as_u16()));
        }
        let html = resp.text().await.map_err(|e| e.to_string())?;
        if let Some(dl) = extract_substring_url(&html, "https://fuckingfast.co/dl/")
            .or_else(|| extract_substring_url(&html, "https://dl.fuckingfast.co/dl/"))
        {
            return Ok(dl);
        }

        // Fallback HTMX POST endpoint (/f/<id>/go)
        let post_path = extract_attr_value(&html, "hx-post").unwrap_or_else(|| {
            let id = parsed
                .path_segments()
                .and_then(|mut s| s.next())
                .unwrap_or("");
            format!("/f/{id}/go")
        });
        if let Ok(post_url) = parsed.join(&post_path) {
            let post_resp = tokio::select! {
                _ = token.cancelled() => return Err("İptal edildi".to_string()),
                r = client
                    .post(post_url.as_str())
                    .header("HX-Request", "true")
                    .header(REFERER, &clean_url)
                    .header("Origin", "https://fuckingfast.co")
                    .send() => r.map_err(|e| format!("FuckingFast POST hatası: {e}"))?,
            };
            if let Some(hx_red) = post_resp
                .headers()
                .get("HX-Redirect")
                .or_else(|| post_resp.headers().get("HX-Location"))
                .and_then(|v| v.to_str().ok())
            {
                if let Ok(target) = parsed.join(hx_red) {
                    return Ok(target.to_string());
                }
            }
            let final_u = post_resp.url().to_string();
            if final_u.contains("/dl/") {
                return Ok(final_u);
            }
            let body = post_resp.text().await.unwrap_or_default();
            if let Some(dl) = extract_substring_url(&body, "https://fuckingfast.co/dl/")
                .or_else(|| extract_substring_url(&body, "https://dl.fuckingfast.co/dl/"))
            {
                return Ok(dl);
            }
        }
        return Err("FuckingFast doğrudan indirme bağlantısı çözülemedi".to_string());
    }

    // MediaFire / Buzzheavier landing page resolution
    if lower.contains("mediafire.com/file/") || lower.contains("buzzheavier.com/") {
        let resp = tokio::select! {
            _ = token.cancelled() => return Err("İptal edildi".to_string()),
            r = client
                .get(&clean_url)
                .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .send() => r.map_err(|e| format!("Sayfa bağlantı hatası: {e}"))?,
        };
        if resp.status().is_success() {
            if let Some(hx_red) = resp
                .headers()
                .get("HX-Redirect")
                .and_then(|v| v.to_str().ok())
            {
                if let Ok(target) = parsed.join(hx_red) {
                    return Ok(target.to_string());
                }
            }
            let html = resp.text().await.unwrap_or_default();
            if let Some(dl) = extract_substring_url(&html, "https://download") {
                return Ok(dl);
            }
            if let Some(hx_get) = extract_attr_value(&html, "hx-get") {
                if let Ok(target) = parsed.join(&hx_get) {
                    return Ok(target.to_string());
                }
            }
        }
    }

    Ok(clean_url)
}

fn extract_substring_url(text: &str, prefix: &str) -> Option<String> {
    let start = text.find(prefix)?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`'))
        .unwrap_or(rest.len());
    let candidate = &rest[..end];
    if candidate.len() > prefix.len() {
        Some(candidate.to_string())
    } else {
        None
    }
}

fn extract_attr_value(html: &str, attr_name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pattern = format!("{attr_name}={quote}");
        if let Some(idx) = html.find(&pattern) {
            let rest = &html[idx + pattern.len()..];
            if let Some(end) = rest.find(quote) {
                let val = rest[..end].trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

struct ProbeResult {
    final_url: String,
    total_bytes: Option<u64>,
    supports_ranges: bool,
    file_name: Option<String>,
}

async fn probe_url(
    client: &Client,
    item: &DownloadItem,
    token: &CancellationToken,
) -> Result<ProbeResult, String> {
    let mut req = client.head(&item.url);
    if let Some(r) = &item.referrer {
        if let Ok(v) = HeaderValue::from_str(r) {
            req = req.header(REFERER, v);
        }
    }
    if let Some(c) = &item.cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            req = req.header(COOKIE, v);
        }
    }

    let head_res = tokio::select! {
        _ = token.cancelled() => return Err("İptal edildi".to_string()),
        r = req.send() => r,
    };

    if let Ok(resp) = head_res {
        if resp.status().is_success() {
            let final_url = resp.url().to_string();
            let headers = resp.headers();
            let total_bytes = headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let supports_ranges = headers
                .get(ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.eq_ignore_ascii_case("bytes"))
                .unwrap_or(false);
            let file_name = parse_content_disposition(headers);
            if total_bytes.is_some() {
                return Ok(ProbeResult {
                    final_url,
                    total_bytes,
                    supports_ranges,
                    file_name,
                });
            }
        }
    }

    let mut req = client.get(&item.url).header(RANGE, "bytes=0-0");
    if let Some(r) = &item.referrer {
        if let Ok(v) = HeaderValue::from_str(r) {
            req = req.header(REFERER, v);
        }
    }
    if let Some(c) = &item.cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            req = req.header(COOKIE, v);
        }
    }

    let resp = tokio::select! {
        _ = token.cancelled() => return Err("İptal edildi".to_string()),
        r = req.send() => r.map_err(|e| format!("Bağlantı hatası: {e}"))?,
    };

    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        return Err(format!("Sunucu hatası: HTTP {}", resp.status().as_u16()));
    }

    let status_code = resp.status().as_u16();
    let final_url = resp.url().to_string();
    let headers = resp.headers();
    let file_name = parse_content_disposition(headers);

    let total_from_range = headers
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.rsplit('/').next())
        .and_then(|s| s.parse::<u64>().ok());

    let total_bytes = total_from_range.or_else(|| {
        if status_code == 200 {
            headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
        } else {
            None
        }
    });

    let supports_ranges = status_code == 206
        || headers
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.eq_ignore_ascii_case("bytes"))
            .unwrap_or(false);

    Ok(ProbeResult {
        final_url,
        total_bytes,
        supports_ranges,
        file_name,
    })
}

fn parse_content_disposition(headers: &HeaderMap) -> Option<String> {
    let val = headers.get(CONTENT_DISPOSITION)?.to_str().ok()?;
    for part in val.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("filename*=") {
            let cleaned = rest
                .trim_start_matches("UTF-8''")
                .trim_start_matches("utf-8''")
                .trim_matches('"');
            let decoded = nova_core::urlencoding_decode(cleaned);
            if !decoded.is_empty() {
                return Some(decoded);
            }
        } else if let Some(rest) = trimmed.strip_prefix("filename=") {
            let cleaned = rest.trim_matches('"').trim_matches('\'');
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn build_segments(total: u64, count: u8) -> Vec<SegmentInfo> {
    let n = (count as u64).max(1);
    let chunk = total / n;
    let mut segments = Vec::with_capacity(n as usize);
    let mut start = 0u64;
    for i in 0..n {
        let end = if i == n - 1 {
            total - 1
        } else {
            start + chunk - 1
        };
        segments.push(SegmentInfo {
            index: i as u8,
            start,
            end,
            downloaded: 0,
            speed_bps: 0.0,
            state: SegmentState::Pending,
        });
        start = end + 1;
    }
    segments
}

fn unique_destination_path(dir: &str, file_name: &str) -> PathBuf {
    let base_path = Path::new(dir).join(file_name);
    if !base_path.exists() {
        return base_path;
    }
    let stem = base_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = base_path.extension().and_then(|e| e.to_str());
    for idx in 1..1000 {
        let candidate_name = match ext {
            Some(e) => format!("{stem} ({idx}).{e}"),
            None => format!("{stem} ({idx})"),
        };
        let candidate = Path::new(dir).join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    base_path
}

fn segment_part_path(part_path: &Path, idx: u8) -> PathBuf {
    let s = part_path.to_string_lossy();
    PathBuf::from(format!("{s}.seg{idx}"))
}

fn cleanup_part_files(part_path: &Path) {
    let _ = std::fs::remove_file(part_path);
    for idx in 0..32u8 {
        let seg_p = segment_part_path(part_path, idx);
        if seg_p.exists() {
            let _ = std::fs::remove_file(seg_p);
        }
    }
}

fn merge_segment_files(part_path: &Path, seg_count: usize, final_dest: &Path) -> std::io::Result<()> {
    if seg_count == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Birleştirilecek parça yok",
        ));
    }
    let seg0_path = segment_part_path(part_path, 0);
    if seg_count > 1 {
        let mut out = OpenOptions::new().append(true).open(&seg0_path)?;
        let mut buf = vec![0u8; 4 * 1024 * 1024];
        for idx in 1..seg_count {
            let sp = segment_part_path(part_path, idx as u8);
            if !sp.exists() {
                continue;
            }
            {
                let mut inp = std::fs::File::open(&sp)?;
                loop {
                    let n = inp.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                }
            }
            let _ = std::fs::remove_file(&sp);
        }
        out.flush()?;
    }
    match std::fs::rename(&seg0_path, final_dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(&seg0_path, final_dest)?;
            let _ = std::fs::remove_file(&seg0_path);
            Ok(())
        }
    }
}

struct SegWriterHandle {
    write_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    recycle_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    task: tokio::task::JoinHandle<Result<(), String>>,
}

impl SegWriterHandle {
    fn spawn(seg_path: &Path, counter: &Arc<AtomicU64>) -> Result<(Self, u64), String> {
        let on_disk = std::fs::metadata(seg_path).map(|m| m.len()).unwrap_or(0);
        counter.store(on_disk, Ordering::Relaxed);
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(seg_path)
            .map_err(|e| format!("Parça dosyası açılamadı: {e}"))?;

        let (write_tx, mut write_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let (recycle_tx, recycle_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        for _ in 0..3 {
            let _ = recycle_tx.try_send(Vec::with_capacity(WRITE_BUFFER_SIZE));
        }

        let ctr = Arc::clone(counter);
        let task = tokio::task::spawn_blocking(move || -> Result<(), String> {
            while let Some(mut chunk) = write_rx.blocking_recv() {
                if !chunk.is_empty() {
                    let len = chunk.len() as u64;
                    f.write_all(&chunk)
                        .map_err(|e| format!("Yazma hatası: {e}"))?;
                    ctr.fetch_add(len, Ordering::Relaxed);
                    chunk.clear();
                }
                let _ = recycle_tx.try_send(chunk);
            }
            f.flush().map_err(|e| format!("Flush hatası: {e}"))?;
            Ok(())
        });

        Ok((
            Self {
                write_tx,
                recycle_rx,
                task,
            },
            on_disk,
        ))
    }

    async fn send_chunk(&mut self, buf: &mut Vec<u8>) -> Result<(), String> {
        if buf.is_empty() {
            return Ok(());
        }
        let next_buf = self
            .recycle_rx
            .try_recv()
            .unwrap_or_else(|_| Vec::with_capacity(WRITE_BUFFER_SIZE));
        let to_send = std::mem::replace(buf, next_buf);
        self.write_tx
            .send(to_send)
            .await
            .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())
    }

    async fn finish(mut self, buf: &mut Vec<u8>) -> Result<(), String> {
        if !buf.is_empty() {
            let to_send = std::mem::take(buf);
            let _ = self.write_tx.send(to_send).await;
        }
        drop(self.write_tx);
        self.task
            .await
            .map_err(|e| format!("Yazma görevi hatası: {e}"))?
    }
}

async fn flush_seg_blocking(
    file: &Arc<std::sync::Mutex<std::fs::File>>,
    buffer: &mut Vec<u8>,
    counter: &Arc<AtomicU64>,
) -> Result<(), String> {
    if buffer.is_empty() {
        return Ok(());
    }
    let len = buffer.len() as u64;
    let to_write = std::mem::replace(buffer, Vec::with_capacity(WRITE_BUFFER_SIZE));
    let f_arc = Arc::clone(file);
    let returned = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut f = f_arc.lock().map_err(|e| format!("Dosya kilidi hatası: {e}"))?;
        f.write_all(&to_write)
            .map_err(|e| format!("Yazma hatası: {e}"))?;
        drop(f);
        let mut recycled = to_write;
        recycled.clear();
        Ok(recycled)
    })
    .await
    .map_err(|e| format!("Yazma görevi hatası: {e}"))??;
    *buffer = returned;
    counter.fetch_add(len, Ordering::Relaxed);
    Ok(())
}

async fn download_range_segment_with_retry(
    client: Client,
    tls_connector: Option<Arc<tokio_native_tls::TlsConnector>>,
    user_agent: String,
    url: String,
    referrer: Option<String>,
    cookies: Option<String>,
    seg: SegmentInfo,
    seg_path: PathBuf,
    counter: Arc<AtomicU64>,
    state: Arc<std::sync::Mutex<SegmentState>>,
    token: CancellationToken,
    max_retries: u8,
    per_seg_limit_bps: u64,
) -> Result<(), String> {
    let mut attempt = 0u8;
    let mut force_reqwest = tls_connector.is_none();
    loop {
        let res = if !force_reqwest {
            if let Some(ref tls) = tls_connector {
                download_range_fast(
                    tls,
                    &user_agent,
                    &url,
                    &referrer,
                    &cookies,
                    &seg,
                    &seg_path,
                    &counter,
                    &state,
                    &token,
                    per_seg_limit_bps,
                )
                .await
            } else {
                Err("FALLBACK_REQWEST".to_string())
            }
        } else {
            download_range_segment_reqwest(
                &client,
                &url,
                &referrer,
                &cookies,
                &seg,
                &seg_path,
                &counter,
                &state,
                &token,
                per_seg_limit_bps,
            )
            .await
        };

        match res {
            Ok(()) => return Ok(()),
            Err(err) => {
                if err == "FALLBACK_REQWEST" {
                    force_reqwest = true;
                    continue;
                }
                if token.is_cancelled() || attempt >= max_retries {
                    if let Ok(mut g) = state.lock() {
                        *g = SegmentState::Failed;
                    }
                    return Err(err);
                }
                attempt += 1;
                let backoff_ms = 500u64 * (1u64 << (attempt - 1).min(4));
                tokio::select! {
                    _ = token.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                }
            }
        }
    }
}

enum FastStream {
    Plain(tokio::net::TcpStream),
    Tls(tokio_native_tls::TlsStream<tokio::net::TcpStream>),
}

impl FastStream {
    async fn read_buf(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            FastStream::Plain(s) => s.read(buf).await,
            FastStream::Tls(s) => s.read(buf).await,
        }
    }

    async fn write_all_bytes(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            FastStream::Plain(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
            FastStream::Tls(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
        }
    }
}

async fn download_range_fast(
    tls_connector: &tokio_native_tls::TlsConnector,
    user_agent: &str,
    url: &str,
    referrer: &Option<String>,
    cookies: &Option<String>,
    seg: &SegmentInfo,
    seg_path: &Path,
    counter: &Arc<AtomicU64>,
    state: &Arc<std::sync::Mutex<SegmentState>>,
    token: &CancellationToken,
    per_seg_limit_bps: u64,
) -> Result<(), String> {
    let (mut writer, already) = SegWriterHandle::spawn(seg_path, counter)?;
    let start_pos = seg.start + already;
    if start_pos > seg.end {
        let mut empty = Vec::new();
        let _ = writer.finish(&mut empty).await;
        if let Ok(mut g) = state.lock() {
            *g = SegmentState::Completed;
        }
        return Ok(());
    }

    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Active;
    }

    let mut current_url = url.to_string();
    let mut stream_opt: Option<FastStream> = None;
    let mut initial_body: Vec<u8> = Vec::new();

    for _hop in 0..6 {
        let parsed = url::Url::parse(&current_url).map_err(|_| "FALLBACK_REQWEST".to_string())?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return Err("FALLBACK_REQWEST".to_string());
        }
        let host = parsed.host_str().ok_or_else(|| "FALLBACK_REQWEST".to_string())?;
        let port = parsed.port_or_known_default().unwrap_or(if scheme == "https" { 443 } else { 80 });

        let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| format!("Parça {} DNS hatası: {e}", seg.index))?
            .collect();
        let addr = addrs
            .iter()
            .find(|a| a.is_ipv4())
            .copied()
            .or_else(|| addrs.into_iter().next())
            .ok_or_else(|| format!("Parça {} DNS boş", seg.index))?;

        let sock = if addr.is_ipv6() {
            tokio::net::TcpSocket::new_v6()
        } else {
            tokio::net::TcpSocket::new_v4()
        }
        .map_err(|e| format!("Parça {} soket hatası: {e}", seg.index))?;

        let _ = sock.set_recv_buffer_size(4 * 1024 * 1024);
        let _ = sock.set_send_buffer_size(256 * 1024);
        let _ = sock.set_nodelay(true);

        let tcp = tokio::select! {
            _ = token.cancelled() => {
                let mut empty = Vec::new();
                let _ = writer.finish(&mut empty).await;
                return Ok(());
            }
            res = tokio::time::timeout(Duration::from_secs(20), sock.connect(addr)) => {
                match res {
                    Ok(Ok(s)) => s,
                    Ok(Err(e)) => return Err(format!("Parça {} TCP bağlantı hatası: {e}", seg.index)),
                    Err(_) => return Err(format!("Parça {} bağlantı zaman aşımı", seg.index)),
                }
            }
        };

        let mut fstream = if scheme == "https" {
            let tls_s = tokio::select! {
                _ = token.cancelled() => {
                    let mut empty = Vec::new();
                    let _ = writer.finish(&mut empty).await;
                    return Ok(());
                }
                res = tokio::time::timeout(Duration::from_secs(20), tls_connector.connect(host, tcp)) => {
                    match res {
                        Ok(Ok(s)) => s,
                        Ok(Err(_)) => return Err("FALLBACK_REQWEST".to_string()),
                        Err(_) => return Err(format!("Parça {} TLS zaman aşımı", seg.index)),
                    }
                }
            };
            FastStream::Tls(tls_s)
        } else {
            FastStream::Plain(tcp)
        };

        let path_q = match parsed.query() {
            Some(q) => format!("{}?{}", parsed.path(), q),
            None => parsed.path().to_string(),
        };
        let host_hdr = match parsed.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };

        let mut req_str = format!(
            "GET {path_q} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: {user_agent}\r\nAccept: */*\r\nRange: bytes={start_pos}-{}\r\nConnection: close\r\n",
            seg.end
        );
        if let Some(r) = referrer {
            if !r.trim().is_empty() {
                req_str.push_str(&format!("Referer: {}\r\n", r.trim()));
            }
        }
        if let Some(c) = cookies {
            if !c.trim().is_empty() {
                req_str.push_str(&format!("Cookie: {}\r\n", c.trim()));
            }
        }
        req_str.push_str("\r\n");

        fstream
            .write_all_bytes(req_str.as_bytes())
            .await
            .map_err(|e| format!("Parça {} istek hatası: {e}", seg.index))?;

        let mut hdr_buf = Vec::with_capacity(8192);
        let mut tmp = [0u8; 4096];
        let hdr_end = loop {
            let n = tokio::select! {
                _ = token.cancelled() => {
                    let mut empty = Vec::new();
                    let _ = writer.finish(&mut empty).await;
                    return Ok(());
                }
                res = fstream.read_buf(&mut tmp) => {
                    res.map_err(|e| format!("Parça {} başlık hatası: {e}", seg.index))?
                }
            };
            if n == 0 {
                return Err(format!("Parça {} boş yanıt", seg.index));
            }
            hdr_buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = hdr_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if hdr_buf.len() > 32 * 1024 {
                return Err("FALLBACK_REQWEST".to_string());
            }
        };

        let hdr_text = String::from_utf8_lossy(&hdr_buf[..hdr_end]);
        let mut lines = hdr_text.lines();
        let status_line = lines.next().unwrap_or("");
        let status_code: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);

        let mut location: Option<String> = None;
        let mut is_chunked = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vt = v.trim();
                if kl == "location" {
                    location = Some(vt.to_string());
                } else if kl == "transfer-encoding" && vt.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                }
            }
        }

        if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = location {
                if let Ok(joined) = parsed.join(&loc) {
                    current_url = joined.to_string();
                    continue;
                }
            }
            return Err("FALLBACK_REQWEST".to_string());
        }

        if is_chunked || (status_code == 200 && start_pos > 0) {
            return Err("FALLBACK_REQWEST".to_string());
        }
        if status_code != 206 && status_code != 200 {
            return Err(format!("Parça {} HTTP {}", seg.index, status_code));
        }

        if hdr_buf.len() > hdr_end + 4 {
            initial_body.extend_from_slice(&hdr_buf[hdr_end + 4..]);
        }
        stream_opt = Some(fstream);
        break;
    }

    let mut fstream = stream_opt.ok_or_else(|| "FALLBACK_REQWEST".to_string())?;
    let mut buffer = Vec::with_capacity(WRITE_BUFFER_SIZE);
    let mut remaining = seg.end - start_pos + 1;

    if !initial_body.is_empty() {
        let take_len = (initial_body.len() as u64).min(remaining) as usize;
        buffer.extend_from_slice(&initial_body[..take_len]);
        remaining -= take_len as u64;
        if buffer.len() >= WRITE_BUFFER_SIZE {
            writer.send_chunk(&mut buffer).await?;
        }
    }

    if remaining > 0 {
        let mut read_buf = vec![0u8; 256 * 1024];
        let mut throttle_start = Instant::now();
        let mut throttle_bytes = 0u64;

        loop {
            let n = tokio::select! {
                _ = token.cancelled() => {
                    writer.finish(&mut buffer).await?;
                    return Ok(());
                }
                res = fstream.read_buf(&mut read_buf) => {
                    res.map_err(|e| format!("Parça {} akış hatası: {e}", seg.index))?
                }
            };
            if n == 0 {
                writer.finish(&mut buffer).await?;
                if remaining > 0 {
                    return Err(format!("Parça {} erken kapandı ({} bayt kaldı)", seg.index, remaining));
                }
                if let Ok(mut g) = state.lock() {
                    *g = SegmentState::Completed;
                }
                return Ok(());
            }
            let take_len = (n as u64).min(remaining) as usize;
            if take_len == 0 {
                break;
            }
            buffer.extend_from_slice(&read_buf[..take_len]);
            remaining -= take_len as u64;
            throttle_bytes += take_len as u64;

            if buffer.len() >= WRITE_BUFFER_SIZE {
                writer.send_chunk(&mut buffer).await?;
            }

            if per_seg_limit_bps > 0 {
                let expected_secs = throttle_bytes as f64 / per_seg_limit_bps as f64;
                let elapsed_secs = throttle_start.elapsed().as_secs_f64();
                if expected_secs > elapsed_secs {
                    let sleep_dur = Duration::from_secs_f64(expected_secs - elapsed_secs);
                    tokio::select! {
                        _ = token.cancelled() => {
                            writer.finish(&mut buffer).await?;
                            return Ok(());
                        }
                        _ = tokio::time::sleep(sleep_dur) => {}
                    }
                }
                if throttle_start.elapsed() > Duration::from_secs(2) {
                    throttle_start = Instant::now();
                    throttle_bytes = 0;
                }
            }

            if remaining == 0 {
                break;
            }
        }
    }

    writer.finish(&mut buffer).await?;
    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Completed;
    }
    Ok(())
}

async fn download_range_segment_reqwest(
    client: &Client,
    url: &str,
    referrer: &Option<String>,
    cookies: &Option<String>,
    seg: &SegmentInfo,
    seg_path: &Path,
    counter: &Arc<AtomicU64>,
    state: &Arc<std::sync::Mutex<SegmentState>>,
    token: &CancellationToken,
    per_seg_limit_bps: u64,
) -> Result<(), String> {
    let (mut writer, already) = SegWriterHandle::spawn(seg_path, counter)?;
    let start_pos = seg.start + already;
    if start_pos > seg.end {
        let mut empty = Vec::new();
        let _ = writer.finish(&mut empty).await;
        if let Ok(mut g) = state.lock() {
            *g = SegmentState::Completed;
        }
        return Ok(());
    }

    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Active;
    }

    let range_header = format!("bytes={}-{}", start_pos, seg.end);
    let mut req = client.get(url).header(RANGE, range_header);
    if let Some(r) = referrer {
        if let Ok(v) = HeaderValue::from_str(r) {
            req = req.header(REFERER, v);
        }
    }
    if let Some(c) = cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            req = req.header(COOKIE, v);
        }
    }

    let resp = tokio::select! {
        _ = token.cancelled() => {
            let mut empty = Vec::new();
            let _ = writer.finish(&mut empty).await;
            return Ok(());
        }
        r = req.send() => r.map_err(|e| format!("Parça {} bağlantı hatası: {e}", seg.index))?,
    };

    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        return Err(format!("Parça {} HTTP {}", seg.index, resp.status().as_u16()));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = Vec::with_capacity(WRITE_BUFFER_SIZE);
    let mut remaining = seg.end - start_pos + 1;
    let mut throttle_start = Instant::now();
    let mut throttle_bytes = 0u64;

    loop {
        let next_chunk = tokio::select! {
            _ = token.cancelled() => {
                writer.finish(&mut buffer).await?;
                return Ok(());
            }
            item = stream.next() => item,
        };

        match next_chunk {
            Some(Ok(bytes)) => {
                let take_len = (bytes.len() as u64).min(remaining) as usize;
                if take_len == 0 {
                    break;
                }
                buffer.extend_from_slice(&bytes[..take_len]);
                remaining -= take_len as u64;
                throttle_bytes += take_len as u64;

                if buffer.len() >= WRITE_BUFFER_SIZE {
                    writer.send_chunk(&mut buffer).await?;
                }

                if per_seg_limit_bps > 0 {
                    let expected_secs = throttle_bytes as f64 / per_seg_limit_bps as f64;
                    let elapsed_secs = throttle_start.elapsed().as_secs_f64();
                    if expected_secs > elapsed_secs {
                        let sleep_dur = Duration::from_secs_f64(expected_secs - elapsed_secs);
                        tokio::select! {
                            _ = token.cancelled() => {
                                writer.finish(&mut buffer).await?;
                                return Ok(());
                            }
                            _ = tokio::time::sleep(sleep_dur) => {}
                        }
                    }
                    if throttle_start.elapsed() > Duration::from_secs(2) {
                        throttle_start = Instant::now();
                        throttle_bytes = 0;
                    }
                }

                if remaining == 0 {
                    break;
                }
            }
            Some(Err(e)) => {
                let _ = writer.finish(&mut buffer).await;
                return Err(format!("Parça {} akış hatası: {e}", seg.index));
            }
            None => {
                writer.finish(&mut buffer).await?;
                if remaining > 0 {
                    return Err(format!("Parça {} erken kapandı ({} bayt kaldı)", seg.index, remaining));
                }
                if let Ok(mut g) = state.lock() {
                    *g = SegmentState::Completed;
                }
                return Ok(());
            }
        }
    }

    writer.finish(&mut buffer).await?;
    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Completed;
    }
    Ok(())
}

async fn download_single_stream(
    client: Client,
    url: String,
    referrer: Option<String>,
    cookies: Option<String>,
    file: Arc<std::sync::Mutex<std::fs::File>>,
    counter: Arc<AtomicU64>,
    state: Arc<std::sync::Mutex<SegmentState>>,
    token: CancellationToken,
    limit_bps: u64,
) -> Result<(), String> {
    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Active;
    }
    counter.store(0, Ordering::Relaxed);

    let mut req = client.get(&url);
    if let Some(r) = &referrer {
        if let Ok(v) = HeaderValue::from_str(r) {
            req = req.header(REFERER, v);
        }
    }
    if let Some(c) = &cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            req = req.header(COOKIE, v);
        }
    }

    let resp = tokio::select! {
        _ = token.cancelled() => return Ok(()),
        r = req.send() => r.map_err(|e| format!("Bağlantı hatası: {e}"))?,
    };

    if !resp.status().is_success() {
        if let Ok(mut g) = state.lock() {
            *g = SegmentState::Failed;
        }
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = Vec::with_capacity(WRITE_BUFFER_SIZE);
    let mut throttle_start = Instant::now();
    let mut throttle_bytes = 0u64;

    loop {
        let next_chunk = tokio::select! {
            _ = token.cancelled() => {
                flush_seg_blocking(&file, &mut buffer, &counter).await?;
                return Ok(());
            }
            item = stream.next() => item,
        };

        match next_chunk {
            Some(Ok(bytes)) => {
                buffer.extend_from_slice(&bytes);
                throttle_bytes += bytes.len() as u64;
                if buffer.len() >= WRITE_BUFFER_SIZE {
                    flush_seg_blocking(&file, &mut buffer, &counter).await?;
                }
                if limit_bps > 0 {
                    let expected_secs = throttle_bytes as f64 / limit_bps as f64;
                    let elapsed_secs = throttle_start.elapsed().as_secs_f64();
                    if expected_secs > elapsed_secs {
                        tokio::time::sleep(Duration::from_secs_f64(expected_secs - elapsed_secs)).await;
                    }
                    if throttle_start.elapsed() > Duration::from_secs(2) {
                        throttle_start = Instant::now();
                        throttle_bytes = 0;
                    }
                }
            }
            Some(Err(e)) => {
                flush_seg_blocking(&file, &mut buffer, &counter).await?;
                if let Ok(mut g) = state.lock() {
                    *g = SegmentState::Failed;
                }
                return Err(format!("Akış hatası: {e}"));
            }
            None => {
                flush_seg_blocking(&file, &mut buffer, &counter).await?;
                break;
            }
        }
    }

    if let Ok(mut g) = state.lock() {
        *g = SegmentState::Completed;
    }
    Ok(())
}
