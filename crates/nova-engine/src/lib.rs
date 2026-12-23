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

fn resolve_destination_dir(settings: &AppSettings, file_name: &str, explicit_dir: Option<&str>) -> String {
    if let Some(d) = explicit_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return d.to_string();
    }
    let ext = file_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ext.is_empty() && !settings.custom_folder_rules.trim().is_empty() {
        for rule in settings.custom_folder_rules.split(';') {
            let trimmed = rule.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((exts_part, target_part)) = trimmed.split_once('=') {
                let target_dir = target_part.trim();
                if target_dir.is_empty() {
                    continue;
                }
                let matched = exts_part
                    .split(',')
                    .map(|x| x.trim().trim_start_matches('.').to_ascii_lowercase())
                    .any(|e| !e.is_empty() && e == ext);
                if matched {
                    return target_dir.to_string();
                }
            }
        }
    }
    settings.download_dir.clone()
}

const DEFAULT_CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const WRITE_BUFFER_SIZE: usize = 2 * 1024 * 1024; // 2 MB lock-free zero-copy I/O buffer

#[derive(Clone, Debug)]
struct HostProfile {
    optimal_conns: Option<u8>,
    max_safe_conns: u8,
}

impl Default for HostProfile {
    fn default() -> Self {
        Self {
            optimal_conns: None,
            max_safe_conns: 32,
        }
    }
}

pub struct DownloadManager {
    items: Arc<RwLock<Vec<DownloadItem>>>,
    settings: Arc<RwLock<AppSettings>>,
    store: Arc<SqliteStore>,
    tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
    client: RwLock<Client>,
    shutdown_flag: Arc<AtomicBool>,
    host_profiles: Arc<RwLock<HashMap<String, HostProfile>>>,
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
            client: RwLock::new(client),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            host_profiles: Arc::new(RwLock::new(HashMap::new())),
        });

        if tokio::runtime::Handle::try_current().is_ok() {
            let weak_mgr = Arc::downgrade(&manager);
            tokio::spawn(async move {
                let mut last_sched_min = String::new();
                let mut retry_counts: HashMap<String, u8> = HashMap::new();
                loop {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    let Some(mgr) = weak_mgr.upgrade() else {
                        break;
                    };
                    if mgr.shutdown_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let s = mgr.settings.read().await.clone();

                    // 1. Scheduler check (HH:MM start & optional end)
                    if s.schedule_enabled {
                        let now_hhmm = chrono::Local::now().format("%H:%M").to_string();
                        if now_hhmm == s.schedule_start_hhmm.trim() && last_sched_min != now_hhmm {
                            last_sched_min = now_hhmm.clone();
                            mgr.resume_all().await;
                        } else if !s.schedule_end_hhmm.trim().is_empty()
                            && now_hhmm == s.schedule_end_hhmm.trim()
                            && last_sched_min != now_hhmm
                        {
                            last_sched_min = now_hhmm;
                            mgr.pause_all().await;
                        }
                    }

                    // 2. Auto-resume on transient network drops (up to 3x per item)
                    if s.auto_retry_network {
                        let candidates: Vec<String> = {
                            let guard = mgr.items.read().await;
                            guard
                                .iter()
                                .filter(|i| i.status == DownloadStatus::Failed)
                                .filter(|i| {
                                    let err = i.error_message.as_deref().unwrap_or("");
                                    err.contains("bağlantı")
                                        || err.contains("zaman aşımı")
                                        || err.contains("DNS")
                                        || err.contains("akış")
                                        || err.contains("erken kapandı")
                                })
                                .map(|i| i.id.clone())
                                .collect()
                        };
                        let max_r = s.max_auto_retries.clamp(1, 10);
                        for cid in candidates {
                            let cnt = retry_counts.entry(cid.clone()).or_insert(0);
                            if *cnt < max_r {
                                *cnt += 1;
                                mgr.resume(&cid).await;
                            }
                        }
                    }
                }
            });
        }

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

    pub async fn get_download(&self, id: &str) -> Option<DownloadItem> {
        let items = self.items.read().await;
        items.iter().find(|i| i.id == id).cloned()
    }

    pub async fn active_count(&self) -> usize {
        let items = self.items.read().await;
        items.iter().filter(|i| i.status.is_active()).count()
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.read().await.clone()
    }

    pub async fn update_settings(self: &Arc<Self>, new_settings: AppSettings) -> Result<(), String> {
        let proxy_trim = new_settings.proxy_url.trim();
        if !proxy_trim.is_empty() && reqwest::Proxy::all(proxy_trim).is_err() {
            return Err("Geçersiz proxy adresi (ör. http://127.0.0.1:8080 veya socks5://127.0.0.1:1080)".to_string());
        }
        if let Ok(new_client) = build_http_client(&new_settings) {
            *self.client.write().await = new_client;
        }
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
        let mut trimmed_url = url.trim().trim_matches('"').trim_matches('\'').to_string();
        if trimmed_url.is_empty() {
            return Err("URL boş olamaz".to_string());
        }
        let lower_u = trimmed_url.to_ascii_lowercase();
        if !lower_u.starts_with("http://") && !lower_u.starts_with("https://") {
            if trimmed_url.contains('.') && !trimmed_url.contains(' ') {
                trimmed_url = format!("https://{trimmed_url}");
            } else {
                return Err("Geçersiz URL (http:// veya https:// ile başlamalı)".to_string());
            }
        }
        {
            let guard = self.items.read().await;
            if let Some(existing) = guard.iter().find(|i| {
                i.url == trimmed_url && (i.status.is_active() || i.status == DownloadStatus::Queued)
            }) {
                return Ok(existing.clone());
            }
        }
        let settings = self.settings.read().await.clone();
        let dest = destination_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(settings.download_dir);
        let _ = std::fs::create_dir_all(&dest);

        let conns = connections.unwrap_or(settings.default_connections).clamp(1, 32);
        let mut item = DownloadItem::new(trimmed_url, file_name, dest, conns, referrer, cookies);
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
                for seg in item.segments.iter_mut() {
                    if seg.state == SegmentState::Active {
                        seg.state = SegmentState::Pending;
                    }
                    seg.speed_bps = 0.0;
                }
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
        let part_to_clean = {
            let mut guard = self.items.write().await;
            if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
                item.status = DownloadStatus::Cancelled;
                item.speed_bps = 0.0;
                item.eta_seconds = None;
                for seg in item.segments.iter_mut() {
                    if seg.state == SegmentState::Active {
                        seg.state = SegmentState::Pending;
                    }
                    seg.speed_bps = 0.0;
                }
                let _ = self.store.upsert_download(item);
                Some(item.part_path())
            } else {
                None
            }
        };
        if let Some(part) = part_to_clean {
            tokio::task::spawn_blocking(move || {
                for _ in 0..3 {
                    cleanup_part_files(&part);
                    if !part.exists() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            });
        }
        self.schedule_queue().await;
    }

    pub async fn remove(self: &Arc<Self>, id: &str, delete_file: bool) {
        if let Some(tok) = self.tokens.lock().await.remove(id) {
            tok.cancel();
        }
        let removed = {
            let mut guard = self.items.write().await;
            guard.iter().position(|i| i.id == id).map(|pos| guard.remove(pos))
        };
        let _ = self.store.delete_download(id);
        if let Some(item) = removed {
            let part = item.part_path();
            let full = item.full_path();
            tokio::task::spawn_blocking(move || {
                for _ in 0..4 {
                    cleanup_part_files(&part);
                    if delete_file && full.exists() {
                        let _ = std::fs::remove_file(&full);
                    }
                    if !part.exists() && (!delete_file || !full.exists()) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            });
        }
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
        let to_remove: Vec<DownloadItem> = guard
            .iter()
            .filter(|i| matches!(i.status, DownloadStatus::Completed | DownloadStatus::Cancelled))
            .cloned()
            .collect();
        guard.retain(|i| !matches!(i.status, DownloadStatus::Completed | DownloadStatus::Cancelled));
        for item in to_remove {
            if item.status == DownloadStatus::Cancelled {
                cleanup_part_files(&item.part_path());
            }
            let _ = self.store.delete_download(&item.id);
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
        let client = match build_http_client(&settings_snap) {
            Ok(c) => c,
            Err(_) => self.client.read().await.clone(),
        };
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

        // 1b. Handle HLS (.m3u8) playlists natively
        if probe_item.url.to_ascii_lowercase().contains(".m3u8") {
            match download_hls_playlist(
                Arc::clone(&self),
                &id,
                &dl_client,
                &mut item,
                &probe_item.url,
                &token,
            )
            .await
            {
                Ok(()) => {}
                Err(e) => {
                    if !token.is_cancelled() {
                        self.mark_failed(&id, e).await;
                    }
                }
            }
            self.tokens.lock().await.remove(&id);
            self.schedule_queue().await;
            return;
        }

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

        if item.downloaded_bytes == 0 {
            item.connections = settings_snap.default_connections.clamp(1, 32);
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
        let fresh_start = item.downloaded_bytes == 0;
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

        let target_url = item.final_url.clone().unwrap_or_else(|| item.url.clone());
        let user_agent = if settings_snap.custom_user_agent.trim().is_empty() {
            DEFAULT_CHROME_UA.to_string()
        } else {
            settings_snap.custom_user_agent.trim().to_string()
        };
        let total_ctr = Arc::new(AtomicU64::new(item.downloaded_bytes));
        let mut run_error: Option<String> = None;

        if use_multi {
            let writer = match DiskWriterHandle::spawn(&part_path, fresh_start, item.total_bytes) {
                Ok(w) => w,
                Err(e) => {
                    self.mark_failed(&id, e).await;
                    self.tokens.lock().await.remove(&id);
                    self.schedule_queue().await;
                    return;
                }
            };
            let pool = Arc::new(WorkPool::from_segments(&item.segments));
            let seg_ctrs: Vec<Arc<AtomicU64>> = item
                .segments
                .iter()
                .map(|s| Arc::new(AtomicU64::new(s.downloaded)))
                .collect();
            let tls_connector: Option<Arc<tokio_native_tls::TlsConnector>> =
                native_tls::TlsConnector::new()
                    .ok()
                    .map(|c| Arc::new(tokio_native_tls::TlsConnector::from(c)));
            let dns_cache = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
            let n_workers = item.segments.len().max(1);
            let host_key = url::Url::parse(&target_url)
                .ok()
                .and_then(|u| u.host_str().map(|s| s.to_ascii_lowercase()))
                .unwrap_or_default();
            let host_prof = if !host_key.is_empty() {
                self.host_profiles.read().await.get(&host_key).cloned().unwrap_or_default()
            } else {
                HostProfile::default()
            };
            let max_allowed = n_workers.min(host_prof.max_safe_conns as usize).max(1);
            let initial_active = if n_workers <= 4 || speed_limit_bps > 0 {
                max_allowed
            } else {
                let default_start = (max_allowed.min(16)) as u8;
                host_prof.optimal_conns.unwrap_or(default_start).clamp(4, max_allowed as u8) as usize
            };
            let active_limit = Arc::new(std::sync::atomic::AtomicUsize::new(initial_active));
            let rate_limited_flag = Arc::new(AtomicBool::new(false));
            let per_seg_limit = if speed_limit_bps > 0 {
                (speed_limit_bps / initial_active.max(1) as u64).max(16 * 1024)
            } else {
                0
            };

            let mut handles = Vec::with_capacity(n_workers);
            for idx in 0..n_workers {
                let h = tokio::spawn(run_work_stealing_worker(
                    idx,
                    dl_client.clone(),
                    tls_connector.clone(),
                    Arc::clone(&dns_cache),
                    user_agent.clone(),
                    target_url.clone(),
                    item.referrer.clone(),
                    item.cookies.clone(),
                    Arc::clone(&pool),
                    Arc::clone(&total_ctr),
                    Arc::clone(&seg_ctrs[idx]),
                    writer.tx_for_worker(idx),
                    writer.recycle_rx(),
                    token.clone(),
                    max_retries,
                    per_seg_limit,
                    Arc::clone(&active_limit),
                    Arc::clone(&rate_limited_flag),
                ));
                handles.push(h);
            }

            let mut last_bytes = total_ctr.load(Ordering::Relaxed);
            let mut last_seg_bytes: Vec<u64> = seg_ctrs.iter().map(|c| c.load(Ordering::Relaxed)).collect();
            let mut last_tick = Instant::now();
            let mut ema_speed = 0.0f64;
            let mut persist_tick = 0u32;
            let mut grad_tick = 0u32;
            let mut grad_prev_speed = 0.0f64;
            let mut grad_flat_ticks = 0u8;
            let mut grad_settled = initial_active >= max_allowed || speed_limit_bps > 0 || host_prof.optimal_conns.is_some();
            let mut learned_opt = host_prof.optimal_conns;

            while !handles.iter().all(|h| h.is_finished()) {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
                last_tick = now;

                let cur_bytes = total_ctr.load(Ordering::Relaxed);
                let delta = cur_bytes.saturating_sub(last_bytes);
                last_bytes = cur_bytes;
                let inst_speed = delta as f64 / dt;
                ema_speed = if ema_speed <= 1.0 {
                    inst_speed
                } else {
                    ema_speed * 0.65 + inst_speed * 0.35
                };

                // Adaptive gradient connection controller (MDM-style):
                // Scales connections up by +4 every 750ms while throughput grows >= 4%,
                // and settles at the sweet spot to avoid TCP window contention on fast CDNs.
                grad_tick += 1;
                if rate_limited_flag.load(Ordering::Relaxed) {
                    grad_settled = true;
                    let capped = active_limit.load(Ordering::Relaxed).max(2) as u8;
                    learned_opt = Some(capped);
                } else if !grad_settled && grad_tick >= 2 && grad_tick % 2 == 0 && ema_speed > 1024.0 {
                    let cur_lim = active_limit.load(Ordering::Relaxed);
                    if grad_prev_speed <= 1.0 {
                        grad_prev_speed = ema_speed;
                        let next_lim = (cur_lim + 8).min(max_allowed);
                        active_limit.store(next_lim, Ordering::Release);
                        if next_lim >= max_allowed {
                            grad_settled = true;
                            learned_opt = Some(next_lim as u8);
                        }
                    } else if ema_speed >= grad_prev_speed * 1.01 {
                        grad_prev_speed = ema_speed;
                        grad_flat_ticks = 0;
                        let next_lim = (cur_lim + 8).min(max_allowed);
                        active_limit.store(next_lim, Ordering::Release);
                        learned_opt = Some(next_lim as u8);
                        if next_lim >= max_allowed {
                            grad_settled = true;
                        }
                    } else {
                        grad_flat_ticks = grad_flat_ticks.saturating_add(1);
                        if grad_flat_ticks >= 2 {
                            grad_settled = true;
                            learned_opt = Some(cur_lim as u8);
                        }
                    }
                }

                let mut seg_speeds = Vec::with_capacity(seg_ctrs.len());
                for (i, ctr) in seg_ctrs.iter().enumerate() {
                    let sb = ctr.load(Ordering::Relaxed);
                    let sd = sb.saturating_sub(last_seg_bytes[i]);
                    last_seg_bytes[i] = sb;
                    let inst_seg = sd as f64 / dt;
                    let prev_seg = item.segments.get(i).map(|s| s.speed_bps).unwrap_or(0.0);
                    let smoothed = if prev_seg <= 1.0 {
                        inst_seg
                    } else {
                        prev_seg * 0.65 + inst_seg * 0.35
                    };
                    seg_speeds.push(smoothed);
                }

                pool.sync_to_segments(&mut item.segments, &seg_speeds);
                item.downloaded_bytes = cur_bytes;
                item.speed_bps = ema_speed;
                item.eta_seconds = item.total_bytes.and_then(|tot| {
                    if ema_speed > 1.0 && tot > cur_bytes {
                        Some(((tot - cur_bytes) as f64 / ema_speed) as u64)
                    } else {
                        None
                    }
                });

                persist_tick += 1;
                let mut guard = self.items.write().await;
                if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                    if target.status == DownloadStatus::Downloading {
                        target.downloaded_bytes = item.downloaded_bytes;
                        target.speed_bps = item.speed_bps;
                        target.eta_seconds = item.eta_seconds;
                        target.segments = item.segments.clone();
                        if persist_tick % 8 == 0 {
                            let _ = self.store.upsert_download(target);
                        }
                    }
                }
            }

            for h in handles {
                match h.await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        if run_error.is_none() {
                            run_error = Some(e);
                        }
                    }
                    Err(e) => {
                        if run_error.is_none() {
                            run_error = Some(format!("İş parçacığı hatası: {e}"));
                        }
                    }
                }
            }
            if !host_key.is_empty() {
                let mut hp_guard = self.host_profiles.write().await;
                let entry = hp_guard.entry(host_key).or_default();
                if rate_limited_flag.load(Ordering::Relaxed) {
                    entry.max_safe_conns = (active_limit.load(Ordering::Relaxed) as u8).max(2);
                    entry.optimal_conns = Some(entry.max_safe_conns);
                } else if let Some(opt) = learned_opt {
                    entry.optimal_conns = Some(opt);
                }
            }
            if let Err(e) = writer.finish().await {
                if run_error.is_none() {
                    run_error = Some(e);
                }
            }
            pool.sync_to_segments(&mut item.segments, &vec![0.0; n_workers]);
        } else {
            let f = single_file.expect("single_file must exist when !use_multi");
            let seg_state = Arc::new(std::sync::Mutex::new(SegmentState::Pending));
            let single_ctr = Arc::new(AtomicU64::new(0));
            let h = tokio::spawn(download_single_stream(
                client.clone(),
                target_url.clone(),
                item.referrer.clone(),
                item.cookies.clone(),
                f,
                Arc::clone(&single_ctr),
                Arc::clone(&seg_state),
                token.clone(),
                speed_limit_bps,
            ));

            let mut last_bytes = 0u64;
            let mut last_tick = Instant::now();
            let mut ema_speed = 0.0f64;

            while !h.is_finished() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
                last_tick = now;

                let cur_bytes = single_ctr.load(Ordering::Relaxed);
                let delta = cur_bytes.saturating_sub(last_bytes);
                last_bytes = cur_bytes;
                total_ctr.store(cur_bytes, Ordering::Relaxed);

                let inst_speed = delta as f64 / dt;
                ema_speed = if ema_speed <= 1.0 {
                    inst_speed
                } else {
                    ema_speed * 0.65 + inst_speed * 0.35
                };

                item.downloaded_bytes = cur_bytes;
                item.speed_bps = ema_speed;
                if let Some(seg) = item.segments.first_mut() {
                    seg.downloaded = cur_bytes;
                    seg.speed_bps = ema_speed;
                    if let Ok(st) = seg_state.lock() {
                        seg.state = *st;
                    }
                }
                item.eta_seconds = item.total_bytes.and_then(|tot| {
                    if ema_speed > 1.0 && tot > cur_bytes {
                        Some(((tot - cur_bytes) as f64 / ema_speed) as u64)
                    } else {
                        None
                    }
                });

                let mut guard = self.items.write().await;
                if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                    if target.status == DownloadStatus::Downloading {
                        target.downloaded_bytes = item.downloaded_bytes;
                        target.speed_bps = item.speed_bps;
                        target.eta_seconds = item.eta_seconds;
                        target.segments = item.segments.clone();
                    }
                }
            }

            match h.await {
                Ok(Ok(())) => {
                    total_ctr.store(single_ctr.load(Ordering::Relaxed), Ordering::Relaxed);
                }
                Ok(Err(e)) => run_error = Some(e),
                Err(e) => run_error = Some(format!("Tek akış hatası: {e}")),
            }
        }

        if token.is_cancelled() {
            let final_bytes = total_ctr.load(Ordering::Relaxed);
            let mut guard = self.items.write().await;
            if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                target.downloaded_bytes = final_bytes;
                target.speed_bps = 0.0;
                target.eta_seconds = None;
                target.segments = item.segments.clone();
                let _ = self.store.upsert_download(target);
            }
        } else if let Some(err) = run_error {
            self.mark_failed(&id, err).await;
        } else {
            let final_dest = unique_destination_path(&item.destination_dir, &item.file_name);
            if let Err(e) = std::fs::rename(&part_path, &final_dest) {
                self.mark_failed(&id, format!("Dosya tamamlanamadı: {e}"))
                    .await;
            } else {
                let final_bytes = item
                    .total_bytes
                    .unwrap_or_else(|| total_ctr.load(Ordering::Relaxed));
                let mut guard = self.items.write().await;
                if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
                    if let Some(name) = final_dest.file_name().and_then(|n| n.to_str()) {
                        target.file_name = name.to_string();
                    }
                    target.downloaded_bytes = final_bytes;
                    target.total_bytes = Some(final_bytes);
                    target.status = DownloadStatus::Completed;
                    target.speed_bps = 0.0;
                    target.eta_seconds = None;
                    target.completed_at = Some(Utc::now());
                    if self.settings.read().await.auto_open_completed {
                        #[cfg(windows)]
                        {
                            let _ = std::process::Command::new("cmd")
                                .args(["/C", "start", "", &target.full_path().to_string_lossy()])
                                .spawn();
                        }
                    }
                    target.error_message = None;
                    target.segments = item.segments.clone();
                    let _ = self.store.upsert_download(target);
                }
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
                        let mut sg = self.settings.write().await;
                        sg.post_download_action = PostDownloadAction::None;
                        let _ = self.store.save_settings(&sg);
                        let mut sg = self.settings.write().await;
                        sg.post_download_action = PostDownloadAction::None;
                        let _ = self.store.save_settings(&sg);
                    }
                    PostDownloadAction::Sleep => {
                        let _ = std::process::Command::new("rundll32.exe")
                            .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                            .spawn();
                        let mut sg = self.settings.write().await;
                        sg.post_download_action = PostDownloadAction::None;
                        let _ = self.store.save_settings(&sg);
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

    let get_res = tokio::select! {
        _ = token.cancelled() => return Err("İptal edildi".to_string()),
        r = req.send() => r,
    };

    let resp = match get_res {
        Ok(r) if r.status().is_success() || r.status().as_u16() == 206 => r,
        _ => {
            let mut hreq = client.head(&item.url);
            if let Some(r) = &item.referrer {
                if let Ok(v) = HeaderValue::from_str(r) {
                    hreq = hreq.header(REFERER, v);
                }
            }
            if let Some(c) = &item.cookies {
                if let Ok(v) = HeaderValue::from_str(c) {
                    hreq = hreq.header(COOKIE, v);
                }
            }
            let head_res = tokio::select! {
                _ = token.cancelled() => return Err("İptal edildi".to_string()),
                r = hreq.send() => r,
            };
            match head_res {
                Ok(r) if r.status().is_success() || r.status().as_u16() == 206 => r,
                _ => {
                    let mut plain_req = client.get(&item.url);
                    if let Some(r) = &item.referrer {
                        if let Ok(v) = HeaderValue::from_str(r) {
                            plain_req = plain_req.header(REFERER, v);
                        }
                    }
                    if let Some(c) = &item.cookies {
                        if let Ok(v) = HeaderValue::from_str(c) {
                            plain_req = plain_req.header(COOKIE, v);
                        }
                    }
                    tokio::select! {
                        _ = token.cancelled() => return Err("İptal edildi".to_string()),
                        r = plain_req.send() => r.map_err(|e| format!("Bağlantı hatası: {e}"))?,
                    }
                }
            }
        }
    };

    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        let code = resp.status().as_u16();
        if matches!(code, 403 | 404 | 410) {
            return Err(format!(
                "Bağlantı süresi dolmuş veya erişim reddedildi (HTTP {code}) — 'Adresi Yenile' ile güncelleyin."
            ));
        }
        return Err(format!("Sunucu hatası: HTTP {code}"));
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

const DISK_WRITER_THREADS: usize = 4;

struct DiskWriterHandle {
    write_txs: Vec<tokio::sync::mpsc::Sender<(u64, Vec<u8>)>>,
    recycle_tx: std::sync::Arc<crossbeam_dummy::RecycleQueue>,
    tasks: Vec<tokio::task::JoinHandle<Result<(), String>>>,
}

mod crossbeam_dummy {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    pub struct RecycleQueue {
        q: Mutex<VecDeque<Vec<u8>>>,
        cap: usize,
    }

    impl RecycleQueue {
        pub fn new(initial: usize, buf_cap: usize) -> Self {
            let mut q = VecDeque::with_capacity(initial + 4);
            for _ in 0..initial {
                q.push_back(Vec::with_capacity(buf_cap));
            }
            Self {
                q: Mutex::new(q),
                cap: buf_cap,
            }
        }

        pub fn pop(&self) -> Vec<u8> {
            if let Ok(mut g) = self.q.lock() {
                if let Some(mut v) = g.pop_front() {
                    v.clear();
                    return v;
                }
            }
            Vec::with_capacity(self.cap)
        }

        pub fn push(&self, mut v: Vec<u8>) {
            v.clear();
            if let Ok(mut g) = self.q.lock() {
                if g.len() < 48 {
                    g.push_back(v);
                }
            }
        }
    }
}

fn write_positioned_all(file: &std::fs::File, offset: u64, mut buf: &[u8]) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut pos = offset;
        while !buf.is_empty() {
            let n = file
                .seek_write(buf, pos)
                .map_err(|e| format!("Yazma hatası: {e}"))?;
            if n == 0 {
                return Err("Yazma hatası: 0 bayt yazıldı".to_string());
            }
            pos += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
            .map_err(|e| format!("Yazma hatası: {e}"))
    }
}

impl DiskWriterHandle {
    fn spawn(part_path: &Path, truncate: bool, total_bytes: Option<u64>) -> Result<Self, String> {
        let mut opts = OpenOptions::new();
        opts.create(true).write(true);
        if truncate {
            opts.truncate(true);
        }
        let f0 = opts
            .open(part_path)
            .map_err(|e| format!("Parça dosyası açılamadı: {e}"))?;
        if truncate {
            if let Some(sz) = total_bytes {
                if sz > 0 {
                    if let Err(e) = f0.set_len(sz) {
                        if matches!(e.raw_os_error(), Some(112) | Some(28)) {
                            return Err("Yetersiz disk alanı — indirme başlatılamadı".to_string());
                        }
                    }
                }
            }
        }
        drop(f0);

        let recycle = Arc::new(crossbeam_dummy::RecycleQueue::new(24, WRITE_BUFFER_SIZE + 256 * 1024));
        let mut write_txs = Vec::with_capacity(DISK_WRITER_THREADS);
        let mut tasks = Vec::with_capacity(DISK_WRITER_THREADS);

        for _ in 0..DISK_WRITER_THREADS {
            let f = OpenOptions::new()
                .write(true)
                .open(part_path)
                .map_err(|e| format!("Paralel yazıcı dosyası açılamadı: {e}"))?;
            let (write_tx, mut write_rx) = tokio::sync::mpsc::channel::<(u64, Vec<u8>)>(64);
            let recycle_clone = Arc::clone(&recycle);
            let task = tokio::task::spawn_blocking(move || -> Result<(), String> {
                while let Some((offset, chunk)) = write_rx.blocking_recv() {
                    if !chunk.is_empty() {
                        write_positioned_all(&f, offset, &chunk)?;
                    }
                    recycle_clone.push(chunk);
                }
                f.sync_data().ok();
                Ok(())
            });
            write_txs.push(write_tx);
            tasks.push(task);
        }

        Ok(Self {
            write_txs,
            recycle_tx: recycle,
            tasks,
        })
    }

    fn tx_for_worker(&self, worker_idx: usize) -> tokio::sync::mpsc::Sender<(u64, Vec<u8>)> {
        self.write_txs[worker_idx % self.write_txs.len()].clone()
    }

    fn recycle_rx(&self) -> Arc<crossbeam_dummy::RecycleQueue> {
        Arc::clone(&self.recycle_tx)
    }

    async fn finish(self) -> Result<(), String> {
        drop(self.write_txs);
        for task in self.tasks {
            task.await
                .map_err(|e| format!("Yazma görevi hatası: {e}"))??;
        }
        Ok(())
    }
}

use std::sync::atomic::AtomicU8;

fn seg_state_to_u8(st: SegmentState) -> u8 {
    match st {
        SegmentState::Pending => 0,
        SegmentState::Active => 1,
        SegmentState::Completed => 2,
        SegmentState::Failed => 3,
    }
}

fn u8_to_seg_state(v: u8) -> SegmentState {
    match v {
        1 => SegmentState::Active,
        2 => SegmentState::Completed,
        3 => SegmentState::Failed,
        _ => SegmentState::Pending,
    }
}

struct AtomicWorkSlot {
    start: AtomicU64,
    end: AtomicU64,
    cursor: AtomicU64,
    state: AtomicU8,
}

struct WorkPool {
    slots: Vec<AtomicWorkSlot>,
    steal_lock: std::sync::Mutex<()>,
}

impl WorkPool {
    fn from_segments(segments: &[SegmentInfo]) -> Self {
        let slots = segments
            .iter()
            .map(|s| {
                let cursor = s.start.saturating_add(s.downloaded);
                let state = if cursor > s.end {
                    SegmentState::Completed
                } else {
                    s.state
                };
                AtomicWorkSlot {
                    start: AtomicU64::new(s.start),
                    end: AtomicU64::new(s.end),
                    cursor: AtomicU64::new(cursor),
                    state: AtomicU8::new(seg_state_to_u8(state)),
                }
            })
            .collect();
        Self {
            slots,
            steal_lock: std::sync::Mutex::new(()),
        }
    }

    #[inline]
    fn is_slot_done(&self, idx: usize) -> bool {
        match self.slots.get(idx) {
            Some(s) => s.cursor.load(Ordering::Acquire) > s.end.load(Ordering::Acquire),
            None => true,
        }
    }

    #[inline]
    fn current_range(&self, idx: usize) -> Option<(u64, u64)> {
        let s = self.slots.get(idx)?;
        let cur = s.cursor.load(Ordering::Acquire);
        let end = s.end.load(Ordering::Acquire);
        if cur <= end {
            if s.state.load(Ordering::Relaxed) != 1 {
                s.state.store(1, Ordering::Release);
            }
            Some((cur, end))
        } else {
            s.state.store(2, Ordering::Release);
            None
        }
    }

    #[inline]
    fn claim_bytes(&self, idx: usize, max_bytes: u64) -> Option<(u64, u64)> {
        let s = self.slots.get(idx)?;
        loop {
            let end = s.end.load(Ordering::Acquire);
            let cur = s.cursor.load(Ordering::Acquire);
            if cur > end {
                return None;
            }
            let avail = end - cur + 1;
            let take = avail.min(max_bytes);
            if s.cursor
                .compare_exchange_weak(cur, cur + take, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                if cur + take > end {
                    s.state.store(2, Ordering::Release);
                }
                return Some((cur, take));
            }
        }
    }

    fn set_state(&self, idx: usize, st: SegmentState) {
        if let Some(s) = self.slots.get(idx) {
            s.state.store(seg_state_to_u8(st), Ordering::Release);
        }
    }

    fn steal_next(&self, thief_idx: usize) -> Option<(u64, u64)> {
        let _guard = self.steal_lock.lock().ok()?;

        // First claim any untouched Pending slot (state == 0) left behind by adaptive gating
        for (i, s) in self.slots.iter().enumerate() {
            if i == thief_idx || s.state.load(Ordering::Acquire) != 0 {
                continue;
            }
            let cur = s.cursor.load(Ordering::Acquire);
            let end = s.end.load(Ordering::Acquire);
            if cur <= end {
                s.state.store(2, Ordering::Release);
                s.cursor.store(end + 1, Ordering::Release);
                let t = &self.slots[thief_idx];
                t.start.store(cur, Ordering::Release);
                t.end.store(end, Ordering::Release);
                t.cursor.store(cur, Ordering::Release);
                t.state.store(1, Ordering::Release);
                return Some((cur, end));
            }
        }

        let mut best_idx: Option<usize> = None;
        let mut best_rem: u64 = 0;

        for (i, s) in self.slots.iter().enumerate() {
            if i == thief_idx || s.state.load(Ordering::Acquire) != 1 {
                continue;
            }
            let cur = s.cursor.load(Ordering::Acquire);
            let end = s.end.load(Ordering::Acquire);
            if cur <= end {
                let rem = end - cur + 1;
                if rem >= 512 * 1024 && rem > best_rem {
                    best_rem = rem;
                    best_idx = Some(i);
                }
            }
        }

        let v_idx = best_idx?;
        let v = &self.slots[v_idx];
        let v_cur = v.cursor.load(Ordering::Acquire);
        let old_end = v.end.load(Ordering::Acquire);
        if v_cur > old_end || (old_end - v_cur + 1) < 512 * 1024 {
            return None;
        }
        let mid = v_cur + (old_end - v_cur + 1) / 2;
        v.end.store(mid - 1, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);
        let check_cur = v.cursor.load(Ordering::Acquire);
        if check_cur >= mid {
            v.end.store(old_end, Ordering::Release);
            return None;
        }

        let t = &self.slots[thief_idx];
        t.start.store(mid, Ordering::Release);
        t.end.store(old_end, Ordering::Release);
        t.cursor.store(mid, Ordering::Release);
        t.state.store(1, Ordering::Release);
        Some((mid, old_end))
    }

    fn sync_to_segments(&self, segments: &mut [SegmentInfo], speeds: &[f64]) {
        for (idx, seg) in segments.iter_mut().enumerate() {
            if let Some(slot) = self.slots.get(idx) {
                let start = slot.start.load(Ordering::Relaxed);
                let end = slot.end.load(Ordering::Relaxed);
                let cur = slot.cursor.load(Ordering::Relaxed);
                seg.start = start;
                seg.end = end;
                seg.downloaded = cur.saturating_sub(start);
                seg.state = u8_to_seg_state(slot.state.load(Ordering::Relaxed));
            }
            if let Some(spd) = speeds.get(idx) {
                seg.speed_bps = *spd;
            }
        }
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

#[allow(clippy::too_many_arguments)]
async fn run_work_stealing_worker(
    worker_idx: usize,
    client: Client,
    tls_connector: Option<Arc<tokio_native_tls::TlsConnector>>,
    dns_cache: Arc<tokio::sync::Mutex<HashMap<(String, u16), Vec<std::net::SocketAddr>>>>,
    user_agent: String,
    url: String,
    referrer: Option<String>,
    cookies: Option<String>,
    pool: Arc<WorkPool>,
    total_ctr: Arc<AtomicU64>,
    seg_ctr: Arc<AtomicU64>,
    write_tx: tokio::sync::mpsc::Sender<(u64, Vec<u8>)>,
    recycle: Arc<crossbeam_dummy::RecycleQueue>,
    token: CancellationToken,
    max_retries: u8,
    per_seg_limit_bps: u64,
    active_limit: Arc<std::sync::atomic::AtomicUsize>,
    rate_limited_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    while worker_idx >= active_limit.load(Ordering::Acquire) {
        if token.is_cancelled() {
            return Ok(());
        }
        // If our slot was already stolen/completed by an active worker, exit cleanly
        if pool.is_slot_done(worker_idx) {
            return Ok(());
        }
        tokio::select! {
            _ = token.cancelled() => return Ok(()),
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    }
    let mut force_reqwest = tls_connector.is_none();
    let mut warm_conn: Option<(String, FastStream)> = None;

    loop {
        if worker_idx >= active_limit.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some((_cur_start, _cur_end)) = pool.current_range(worker_idx).or_else(|| pool.steal_next(worker_idx)) else {
            pool.set_state(worker_idx, SegmentState::Completed);
            return Ok(());
        };

        let mut attempt = 0u8;
        loop {
            if token.is_cancelled() {
                return Ok(());
            }
            let Some((start_pos, target_end)) = pool.current_range(worker_idx) else {
                break;
            };

            let res = if !force_reqwest {
                if let Some(ref tls) = tls_connector {
                    download_range_fast(
                        worker_idx,
                        tls,
                        &dns_cache,
                        &mut warm_conn,
                        &user_agent,
                        &url,
                        &referrer,
                        &cookies,
                        start_pos,
                        target_end,
                        &pool,
                        &total_ctr,
                        &seg_ctr,
                        &write_tx,
                        &recycle,
                        &token,
                        per_seg_limit_bps,
                    )
                    .await
                } else {
                    Err("FALLBACK_REQWEST".to_string())
                }
            } else {
                download_range_segment_reqwest(
                    worker_idx,
                    &client,
                    &url,
                    &referrer,
                    &cookies,
                    start_pos,
                    target_end,
                    &pool,
                    &total_ctr,
                    &seg_ctr,
                    &write_tx,
                    &recycle,
                    &token,
                    per_seg_limit_bps,
                )
                .await
            };

            match res {
                Ok(()) => break,
                Err(err) => {
                    if err == "FALLBACK_REQWEST" {
                        force_reqwest = true;
                        continue;
                    }
                    if err.starts_with("RATE_LIMIT:") {
                        rate_limited_flag.store(true, Ordering::Release);
                        let cur_lim = active_limit.load(Ordering::Acquire);
                        let next_lim = ((cur_lim * 3) / 4).max(2);
                        active_limit.store(next_lim, Ordering::Release);
                        if worker_idx >= next_lim {
                            return Ok(());
                        }
                    }
                    if token.is_cancelled() || attempt >= max_retries {
                        pool.set_state(worker_idx, SegmentState::Failed);
                        return Err(err);
                    }
                    attempt += 1;
                    let backoff_ms = 400u64 * (1u64 << (attempt - 1).min(4));
                    tokio::select! {
                        _ = token.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                    }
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

    async fn read_buf_vec(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        match self {
            FastStream::Plain(s) => s.read_buf(buf).await,
            FastStream::Tls(s) => s.read_buf(buf).await,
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

#[allow(clippy::too_many_arguments)]
async fn download_range_fast(
    worker_idx: usize,
    tls_connector: &tokio_native_tls::TlsConnector,
    dns_cache: &tokio::sync::Mutex<HashMap<(String, u16), Vec<std::net::SocketAddr>>>,
    warm_conn: &mut Option<(String, FastStream)>,
    user_agent: &str,
    url: &str,
    referrer: &Option<String>,
    cookies: &Option<String>,
    start_pos: u64,
    target_end: u64,
    pool: &WorkPool,
    total_ctr: &Arc<AtomicU64>,
    seg_ctr: &Arc<AtomicU64>,
    write_tx: &tokio::sync::mpsc::Sender<(u64, Vec<u8>)>,
    recycle: &Arc<crossbeam_dummy::RecycleQueue>,
    token: &CancellationToken,
    per_seg_limit_bps: u64,
) -> Result<(), String> {
    if start_pos > target_end {
        return Ok(());
    }

    let mut current_url = url.to_string();
    let mut stream_opt: Option<(String, FastStream)> = None;
    let mut initial_body: Vec<u8> = Vec::new();
    let mut server_keep_alive = false;
    let mut expected_body_len: Option<u64> = None;

    for _hop in 0..6 {
        let parsed = url::Url::parse(&current_url).map_err(|_| "FALLBACK_REQWEST".to_string())?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return Err("FALLBACK_REQWEST".to_string());
        }
        let host = parsed.host_str().ok_or_else(|| "FALLBACK_REQWEST".to_string())?;
        let port = parsed
            .port_or_known_default()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });

        let conn_key = format!("{scheme}://{host}:{port}");
        let mut reused_warm = false;
        let mut fstream = if let Some((wk, ws)) = warm_conn.take() {
            if wk == conn_key {
                reused_warm = true;
                ws
            } else {
                drop(ws);
                open_fast_stream(worker_idx, scheme, host, port, tls_connector, dns_cache, token).await?
            }
        } else {
            open_fast_stream(worker_idx, scheme, host, port, tls_connector, dns_cache, token).await?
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
            "GET {path_q} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: {user_agent}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nRange: bytes={start_pos}-{target_end}\r\nConnection: keep-alive\r\n"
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

        if fstream.write_all_bytes(req_str.as_bytes()).await.is_err() {
            if reused_warm {
                fstream = open_fast_stream(worker_idx, scheme, host, port, tls_connector, dns_cache, token).await?;
                fstream
                    .write_all_bytes(req_str.as_bytes())
                    .await
                    .map_err(|e| format!("Parça {worker_idx} istek hatası: {e}"))?;
                reused_warm = false;
            } else {
                return Err(format!("Parça {worker_idx} istek gönderilemedi"));
            }
        }

        let mut hdr_buf = Vec::with_capacity(8192);
        let mut tmp = [0u8; 4096];
        let hdr_end = loop {
            let n = tokio::select! {
                _ = token.cancelled() => return Ok(()),
                res = fstream.read_buf(&mut tmp) => {
                    match res {
                        Ok(n) => n,
                        Err(e) => {
                            if reused_warm && hdr_buf.is_empty() {
                                fstream = open_fast_stream(worker_idx, scheme, host, port, tls_connector, dns_cache, token).await?;
                                fstream
                                    .write_all_bytes(req_str.as_bytes())
                                    .await
                                    .map_err(|e2| format!("Parça {worker_idx} istek hatası: {e2}"))?;
                                reused_warm = false;
                                continue;
                            }
                            return Err(format!("Parça {worker_idx} başlık hatası: {e}"));
                        }
                    }
                }
            };
            if n == 0 {
                if reused_warm && hdr_buf.is_empty() {
                    fstream = open_fast_stream(worker_idx, scheme, host, port, tls_connector, dns_cache, token).await?;
                    fstream
                        .write_all_bytes(req_str.as_bytes())
                        .await
                        .map_err(|e| format!("Parça {worker_idx} istek hatası: {e}"))?;
                    reused_warm = false;
                    continue;
                }
                return Err(format!("Parça {worker_idx} boş yanıt"));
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
        let mut conn_close = false;
        let mut resp_len: Option<u64> = None;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vt = v.trim();
                if kl == "location" {
                    location = Some(vt.to_string());
                } else if kl == "transfer-encoding" && vt.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                } else if kl == "connection" && vt.to_ascii_lowercase().contains("close") {
                    conn_close = true;
                } else if kl == "content-length" {
                    resp_len = vt.parse::<u64>().ok();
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
        if status_code == 429 || status_code == 503 {
            return Err(format!("RATE_LIMIT:{status_code}"));
        }
        if status_code != 206 && status_code != 200 {
            return Err(format!("Parça {worker_idx} HTTP {status_code}"));
        }

        if hdr_buf.len() > hdr_end + 4 {
            initial_body.extend_from_slice(&hdr_buf[hdr_end + 4..]);
        }
        server_keep_alive = !conn_close && resp_len.is_some();
        expected_body_len = resp_len;
        stream_opt = Some((conn_key, fstream));
        break;
    }

    let (conn_key, mut fstream) = stream_opt.ok_or_else(|| "FALLBACK_REQWEST".to_string())?;
    let mut bytes_read_from_resp = initial_body.len() as u64;
    let mut buffer = recycle.pop();
    let mut buf_offset = start_pos;

    if !initial_body.is_empty() {
        if let Some((offset, take)) = pool.claim_bytes(worker_idx, initial_body.len() as u64) {
            if take > 0 {
                buf_offset = offset;
                buffer.extend_from_slice(&initial_body[..take as usize]);
                total_ctr.fetch_add(take, Ordering::Relaxed);
                seg_ctr.fetch_add(take, Ordering::Relaxed);
                if buffer.len() >= WRITE_BUFFER_SIZE {
                    let to_send = std::mem::replace(&mut buffer, recycle.pop());
                    write_tx
                        .send((buf_offset, to_send))
                        .await
                        .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
                    buf_offset = offset + take;
                }
            }
        }
    }

    let mut throttle_start = Instant::now();
    let mut throttle_bytes = 0u64;

    loop {
        if pool.current_range(worker_idx).is_none() {
            break;
        }
        if buffer.capacity().saturating_sub(buffer.len()) < 256 * 1024 {
            buffer.reserve(512 * 1024);
        }
        let prev_len = buffer.len();
        let n = tokio::select! {
            _ = token.cancelled() => {
                if !buffer.is_empty() {
                    let to_send = std::mem::take(&mut buffer);
                    let _ = write_tx.send((buf_offset, to_send)).await;
                }
                return Ok(());
            }
            res = fstream.read_buf_vec(&mut buffer) => {
                res.map_err(|e| format!("Parça {worker_idx} akış hatası: {e}"))?
            }
        };
        if n == 0 {
            if !buffer.is_empty() {
                let to_send = std::mem::take(&mut buffer);
                write_tx
                    .send((buf_offset, to_send))
                    .await
                    .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
            }
            if pool.current_range(worker_idx).is_some() {
                return Err(format!("Parça {worker_idx} erken kapandı"));
            }
            return Ok(());
        }
        bytes_read_from_resp += n as u64;

        let Some((offset, take)) = pool.claim_bytes(worker_idx, n as u64) else {
            buffer.truncate(prev_len);
            break;
        };
        if take == 0 {
            buffer.truncate(prev_len);
            break;
        }
        if prev_len == 0 {
            buf_offset = offset;
        }
        if take < n as u64 {
            buffer.truncate(prev_len + take as usize);
        }
        total_ctr.fetch_add(take, Ordering::Relaxed);
        seg_ctr.fetch_add(take, Ordering::Relaxed);
        throttle_bytes += take;

        if buffer.len() >= WRITE_BUFFER_SIZE {
            let to_send = std::mem::replace(&mut buffer, recycle.pop());
            write_tx
                .send((buf_offset, to_send))
                .await
                .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
            buf_offset = offset + take;
        }

        if per_seg_limit_bps > 0 {
            let expected_secs = throttle_bytes as f64 / per_seg_limit_bps as f64;
            let elapsed_secs = throttle_start.elapsed().as_secs_f64();
            if expected_secs > elapsed_secs {
                let sleep_dur = Duration::from_secs_f64(expected_secs - elapsed_secs);
                tokio::select! {
                    _ = token.cancelled() => {
                        if !buffer.is_empty() {
                            let to_send = std::mem::take(&mut buffer);
                            let _ = write_tx.send((buf_offset, to_send)).await;
                        }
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
    }

    if !buffer.is_empty() {
        let to_send = std::mem::take(&mut buffer);
        write_tx
            .send((buf_offset, to_send))
            .await
            .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
    }
    if server_keep_alive {
        if let Some(exp) = expected_body_len {
            if bytes_read_from_resp == exp {
                *warm_conn = Some((conn_key, fstream));
            }
        }
    }
    Ok(())
}

async fn open_fast_stream(
    worker_idx: usize,
    scheme: &str,
    host: &str,
    port: u16,
    tls_connector: &tokio_native_tls::TlsConnector,
    dns_cache: &tokio::sync::Mutex<HashMap<(String, u16), Vec<std::net::SocketAddr>>>,
    token: &CancellationToken,
) -> Result<FastStream, String> {
    let addr = {
        let cached = dns_cache.lock().await.get(&(host.to_string(), port)).cloned();
        if let Some(list) = cached {
            list[worker_idx % list.len()]
        } else {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| format!("Parça {worker_idx} DNS hatası: {e}"))?
                .collect();
            let mut v4: Vec<std::net::SocketAddr> = addrs.iter().filter(|a| a.is_ipv4()).copied().collect();
            if v4.is_empty() {
                v4 = addrs;
            }
            if v4.is_empty() {
                return Err(format!("Parça {worker_idx} DNS boş"));
            }
            let picked = v4[worker_idx % v4.len()];
            dns_cache
                .lock()
                .await
                .insert((host.to_string(), port), v4);
            picked
        }
    };

    let sock = if addr.is_ipv6() {
        tokio::net::TcpSocket::new_v6()
    } else {
        tokio::net::TcpSocket::new_v4()
    }
    .map_err(|e| format!("Parça {worker_idx} soket hatası: {e}"))?;

    let _ = sock.set_recv_buffer_size(4 * 1024 * 1024);
    let _ = sock.set_send_buffer_size(256 * 1024);
    let _ = sock.set_nodelay(true);

    let tcp = tokio::select! {
        _ = token.cancelled() => return Err("İptal edildi".to_string()),
        res = tokio::time::timeout(Duration::from_secs(20), sock.connect(addr)) => {
            match res {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return Err(format!("Parça {worker_idx} TCP bağlantı hatası: {e}")),
                Err(_) => return Err(format!("Parça {worker_idx} bağlantı zaman aşımı")),
            }
        }
    };

    if scheme == "https" {
        let tls_s = tokio::select! {
            _ = token.cancelled() => return Err("İptal edildi".to_string()),
            res = tokio::time::timeout(Duration::from_secs(20), tls_connector.connect(host, tcp)) => {
                match res {
                    Ok(Ok(s)) => s,
                    Ok(Err(_)) => return Err("FALLBACK_REQWEST".to_string()),
                    Err(_) => return Err(format!("Parça {worker_idx} TLS zaman aşımı")),
                }
            }
        };
        Ok(FastStream::Tls(tls_s))
    } else {
        Ok(FastStream::Plain(tcp))
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_range_segment_reqwest(
    worker_idx: usize,
    client: &Client,
    url: &str,
    referrer: &Option<String>,
    cookies: &Option<String>,
    start_pos: u64,
    target_end: u64,
    pool: &WorkPool,
    total_ctr: &Arc<AtomicU64>,
    seg_ctr: &Arc<AtomicU64>,
    write_tx: &tokio::sync::mpsc::Sender<(u64, Vec<u8>)>,
    recycle: &Arc<crossbeam_dummy::RecycleQueue>,
    token: &CancellationToken,
    per_seg_limit_bps: u64,
) -> Result<(), String> {
    if start_pos > target_end {
        return Ok(());
    }

    let range_header = format!("bytes={start_pos}-{target_end}");
    let mut req = client.get(url).header(RANGE, range_header).header("Accept-Encoding", "identity");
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
        _ = token.cancelled() => return Ok(()),
        r = req.send() => r.map_err(|e| format!("Parça {worker_idx} bağlantı hatası: {e}"))?,
    };

    let code = resp.status().as_u16();
    if code == 429 || code == 503 {
        return Err(format!("RATE_LIMIT:{code}"));
    }
    if !resp.status().is_success() && code != 206 {
        return Err(format!("Parça {worker_idx} HTTP {code}"));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = recycle.pop();
    let mut buf_offset = start_pos;
    let mut throttle_start = Instant::now();
    let mut throttle_bytes = 0u64;

    loop {
        if pool.current_range(worker_idx).is_none() {
            break;
        }
        let next_chunk = tokio::select! {
            _ = token.cancelled() => {
                if !buffer.is_empty() {
                    let to_send = std::mem::take(&mut buffer);
                    let _ = write_tx.send((buf_offset, to_send)).await;
                }
                return Ok(());
            }
            item = stream.next() => item,
        };

        match next_chunk {
            Some(Ok(bytes)) => {
                let Some((offset, take)) = pool.claim_bytes(worker_idx, bytes.len() as u64) else {
                    break;
                };
                if take == 0 {
                    break;
                }
                if buffer.is_empty() {
                    buf_offset = offset;
                }
                buffer.extend_from_slice(&bytes[..take as usize]);
                total_ctr.fetch_add(take, Ordering::Relaxed);
                seg_ctr.fetch_add(take, Ordering::Relaxed);
                throttle_bytes += take;

                if buffer.len() >= WRITE_BUFFER_SIZE {
                    let to_send = std::mem::replace(&mut buffer, recycle.pop());
                    write_tx
                        .send((buf_offset, to_send))
                        .await
                        .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
                    buf_offset = offset + take;
                }

                if per_seg_limit_bps > 0 {
                    let expected_secs = throttle_bytes as f64 / per_seg_limit_bps as f64;
                    let elapsed_secs = throttle_start.elapsed().as_secs_f64();
                    if expected_secs > elapsed_secs {
                        let sleep_dur = Duration::from_secs_f64(expected_secs - elapsed_secs);
                        tokio::select! {
                            _ = token.cancelled() => {
                                if !buffer.is_empty() {
                                    let to_send = std::mem::take(&mut buffer);
                                    let _ = write_tx.send((buf_offset, to_send)).await;
                                }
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
            }
            Some(Err(e)) => {
                if !buffer.is_empty() {
                    let to_send = std::mem::take(&mut buffer);
                    let _ = write_tx.send((buf_offset, to_send)).await;
                }
                return Err(format!("Parça {worker_idx} akış hatası: {e}"));
            }
            None => break,
        }
    }

    if !buffer.is_empty() {
        let to_send = std::mem::take(&mut buffer);
        write_tx
            .send((buf_offset, to_send))
            .await
            .map_err(|_| "Disk yazıcı kanalı kapandı".to_string())?;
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


async fn download_hls_playlist(
    mgr: Arc<DownloadManager>,
    id: &str,
    client: &Client,
    item: &mut DownloadItem,
    m3u8_url: &str,
    token: &CancellationToken,
) -> Result<(), String> {
    let mut playlist_url = m3u8_url.to_string();
    let mut text = client
        .get(&playlist_url)
        .send()
        .await
        .map_err(|e| format!("HLS bağlantı hatası: {e}"))?
        .text()
        .await
        .map_err(|e| format!("HLS okuma hatası: {e}"))?;

    // If master playlist, pick highest bandwidth variant
    if text.contains("#EXT-X-STREAM-INF") {
        let base = url::Url::parse(&playlist_url).map_err(|e| format!("URL hatası: {e}"))?;
        let mut best_bw: u64 = 0;
        let mut best_uri: Option<String> = None;
        let mut next_bw: u64 = 0;
        for line in text.lines().map(str::trim) {
            if line.starts_with("#EXT-X-STREAM-INF") {
                next_bw = line
                    .split(',')
                    .find_map(|p| p.trim().strip_prefix("BANDWIDTH="))
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1);
            } else if !line.is_empty() && !line.starts_with('#') {
                if next_bw >= best_bw {
                    best_bw = next_bw;
                    if let Ok(joined) = base.join(line) {
                        best_uri = Some(joined.to_string());
                    }
                }
                next_bw = 0;
            }
        }
        if let Some(u) = best_uri {
            playlist_url = u;
            text = client
                .get(&playlist_url)
                .send()
                .await
                .map_err(|e| format!("HLS alt akış hatası: {e}"))?
                .text()
                .await
                .map_err(|e| format!("HLS alt akış okuma hatası: {e}"))?;
        }
    }

    let base = url::Url::parse(&playlist_url).map_err(|e| format!("HLS URL hatası: {e}"))?;
    let seg_urls: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| base.join(l).ok().map(|u| u.to_string()))
        .collect();

    if seg_urls.is_empty() {
        return Err("HLS listesinde medya parçası bulunamadı".to_string());
    }

    if item.file_name.ends_with(".m3u8") || !item.file_name.contains('.') {
        let stem = item.file_name.trim_end_matches(".m3u8");
        item.file_name = sanitize_filename(&format!("{stem}.ts"));
    }
    item.status = DownloadStatus::Downloading;
    {
        let mut guard = mgr.items.write().await;
        if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
            *target = item.clone();
            let _ = mgr.store.upsert_download(target);
        }
    }

    let _ = std::fs::create_dir_all(&item.destination_dir);
    let part_path = item.part_path();
    let mut out_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&part_path)
        .map_err(|e| format!("HLS dosya hatası: {e}"))?;

    let total_segs = seg_urls.len();
    let mut done_segs = 0usize;
    let mut downloaded_total = 0u64;
    let started = Instant::now();

    for chunk in seg_urls.chunks(8) {
        if token.is_cancelled() {
            return Ok(());
        }
        let mut handles = Vec::with_capacity(chunk.len());
        for seg_u in chunk {
            let c = client.clone();
            let u = seg_u.clone();
            let tok = token.clone();
            handles.push(tokio::spawn(async move {
                tokio::select! {
                    _ = tok.cancelled() => Err("İptal edildi".to_string()),
                    res = c.get(&u).send() => {
                        let resp = res.map_err(|e| format!("HLS parça hatası: {e}"))?;
                        if !resp.status().is_success() {
                            return Err(format!("HLS HTTP {}", resp.status().as_u16()));
                        }
                        resp.bytes().await.map_err(|e| format!("HLS bayt hatası: {e}"))
                    }
                }
            }));
        }
        for h in handles {
            let bytes = h.await.map_err(|e| format!("HLS görev hatası: {e}"))??;
            out_file.write_all(&bytes).map_err(|e| format!("HLS yazma hatası: {e}"))?;
            downloaded_total += bytes.len() as u64;
        }
        done_segs += chunk.len();
        let elapsed = started.elapsed().as_secs_f64().max(0.1);
        let speed = downloaded_total as f64 / elapsed;
        let mut guard = mgr.items.write().await;
        if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
            target.downloaded_bytes = downloaded_total;
            target.speed_bps = speed;
            target.total_bytes = Some((downloaded_total as f64 * (total_segs as f64 / done_segs.max(1) as f64)).max(downloaded_total as f64) as u64);
        }
    }
    out_file.flush().map_err(|e| format!("HLS flush hatası: {e}"))?;
    drop(out_file);

    let final_dest = unique_destination_path(&item.destination_dir, &item.file_name);
    std::fs::rename(&part_path, &final_dest).map_err(|e| format!("HLS yeniden adlandırma hatası: {e}"))?;

    let mut guard = mgr.items.write().await;
    if let Some(target) = guard.iter_mut().find(|i| i.id == id) {
        if let Some(name) = final_dest.file_name().and_then(|n| n.to_str()) {
            target.file_name = name.to_string();
        }
        target.downloaded_bytes = downloaded_total;
        target.total_bytes = Some(downloaded_total);
        target.status = DownloadStatus::Completed;
        target.speed_bps = 0.0;
        target.eta_seconds = None;
        target.completed_at = Some(Utc::now());
        let _ = mgr.store.upsert_download(target);
    }
    Ok(())
}
