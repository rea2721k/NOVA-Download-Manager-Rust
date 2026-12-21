use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn label_tr(&self) -> &'static str {
        match self {
            Self::Queued => "Sırada",
            Self::Probing => "Bağlanıyor",
            Self::Downloading => "İndiriliyor",
            Self::Paused => "Duraklatıldı",
            Self::Completed => "Tamamlandı",
            Self::Failed => "Hatalı",
            Self::Cancelled => "İptal Edildi",
        }
    }

    pub fn label(&self, lang: AppLang) -> &'static str {
        match lang {
            AppLang::Tr => self.label_tr(),
            AppLang::En => match self {
                Self::Queued => "Queued",
                Self::Probing => "Connecting",
                Self::Downloading => "Downloading",
                Self::Paused => "Paused",
                Self::Completed => "Completed",
                Self::Failed => "Failed",
                Self::Cancelled => "Cancelled",
            },
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Downloading | Self::Probing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentState {
    Pending,
    Active,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentInfo {
    pub index: u8,
    pub start: u64,
    pub end: u64,
    pub downloaded: u64,
    pub speed_bps: f64,
    pub state: SegmentState,
}

impl SegmentInfo {
    pub fn total(&self) -> u64 {
        if self.end >= self.start {
            self.end - self.start + 1
        } else {
            0
        }
    }

    pub fn progress(&self) -> f32 {
        let t = self.total();
        if t == 0 {
            if self.state == SegmentState::Completed {
                1.0
            } else {
                0.0
            }
        } else {
            (self.downloaded as f32 / t as f32).clamp(0.0, 1.0)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCategory {
    Archives,
    Programs,
    Videos,
    Audio,
    Documents,
    Other,
}

impl FileCategory {
    pub fn from_filename(name: &str) -> Self {
        let lower_name = name.to_ascii_lowercase();
        for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
            if lower_name.ends_with(compound) {
                return Self::Archives;
            }
        }
        let ext = name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "lz4" | "iso" | "cab" | "img" => Self::Archives,
            "exe" | "msi" | "msix" | "bat" | "cmd" | "appx" | "dll" | "ps1" | "sh" => Self::Programs,
            "mp4" | "mkv" | "avi" | "mov" | "webm" | "flv" | "wmv" | "m4v" | "ts" => Self::Videos,
            "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "opus" | "wma" => Self::Audio,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" | "rtf" | "epub" => {
                Self::Documents
            }
            _ => Self::Other,
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            Self::Archives => "ARŞİV",
            Self::Programs => "UYGULAMA",
            Self::Videos => "VİDEO",
            Self::Audio => "SES",
            Self::Documents => "BELGE",
            Self::Other => "DOSYA",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub final_url: Option<String>,
    pub file_name: String,
    pub destination_dir: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub speed_bps: f64,
    pub eta_seconds: Option<u64>,
    pub status: DownloadStatus,
    pub error_message: Option<String>,
    pub connections: u8,
    pub supports_ranges: bool,
    pub segments: Vec<SegmentInfo>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub source_host: String,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
}

impl DownloadItem {
    pub fn new(
        url: String,
        file_name: Option<String>,
        destination_dir: String,
        connections: u8,
        referrer: Option<String>,
        cookies: Option<String>,
    ) -> Self {
        let host = Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "web".to_string());

        let derived_name = file_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));

        Self {
            id: Uuid::new_v4().to_string(),
            url,
            final_url: None,
            file_name: sanitize_filename(&derived_name),
            destination_dir,
            total_bytes: None,
            downloaded_bytes: 0,
            speed_bps: 0.0,
            eta_seconds: None,
            status: DownloadStatus::Queued,
            error_message: None,
            connections: connections.clamp(1, 32),
            supports_ranges: false,
            segments: Vec::new(),
            created_at: Utc::now(),
            completed_at: None,
            source_host: host,
            referrer,
            cookies,
        }
    }

    pub fn progress(&self) -> f32 {
        if self.status == DownloadStatus::Completed {
            return 1.0;
        }
        match self.total_bytes {
            Some(total) if total > 0 => (self.downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub fn full_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.destination_dir).join(&self.file_name)
    }

    pub fn part_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.destination_dir).join(format!("{}.novapart", self.file_name))
    }

    pub fn category(&self) -> FileCategory {
        FileCategory::from_filename(&self.file_name)
    }
}

pub fn infer_filename_from_url(raw_url: &str) -> String {
    if let Ok(parsed) = Url::parse(raw_url) {
        if let Some(frag) = parsed.fragment() {
            let f = urlencoding_decode(frag.trim());
            if !f.is_empty() && f.contains('.') && !f.contains('/') && f.len() < 160 {
                return sanitize_filename(&f);
            }
        }
        if let Some(segments) = parsed.path_segments() {
            if let Some(last) = segments.filter(|s| !s.is_empty()).last() {
                let decoded = urlencoding_decode(last);
                let clean = sanitize_filename(&decoded);
                if !clean.is_empty() {
                    return clean;
                }
            }
        }
        if let Some(host) = parsed.host_str() {
            return format!("{}_download.bin", sanitize_filename(host));
        }
    }
    format!("nova_download_{}.bin", &Uuid::new_v4().to_string()[..8])
}

pub fn urlencoding_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn sanitize_filename(name: &str) -> String {
    let invalid = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let cleaned: String = name
        .chars()
        .map(|c| if invalid.contains(&c) || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        return "download.bin".to_string();
    }
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    );
    if reserved {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.2} {}", val, UNITS[idx])
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 1.0 {
        return "-".to_string();
    }
    format!("{}/s", format_bytes(bps as u64))
}

pub fn format_eta(seconds: Option<u64>) -> String {
    format_eta_lang(seconds, AppLang::Tr)
}

pub fn format_eta_lang(seconds: Option<u64>, lang: AppLang) -> String {
    let Some(s) = seconds else {
        return "-".to_string();
    };
    let (s_u, m_u, h_u) = match lang {
        AppLang::Tr => ("sn", "dk", "sa"),
        AppLang::En => ("s", "m", "h"),
    };
    if s < 60 {
        format!("{} {}", s, s_u)
    } else if s < 3600 {
        format!("{} {} {:02} {}", s / 60, m_u, s % 60, s_u)
    } else {
        format!("{} {} {:02} {}", s / 3600, h_u, (s % 3600) / 60, m_u)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PostDownloadAction {
    #[default]
    None,
    Sleep,
    Shutdown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AppLang {
    #[default]
    Tr,
    En,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub settings_version: u32,
    pub language: AppLang,
    pub download_dir: String,
    pub max_concurrent_downloads: u8,
    pub default_connections: u8,
    pub start_with_windows: bool,
    pub speed_limit_kbps: u64,
    pub max_retries: u8,
    pub proxy_url: String,
    pub custom_user_agent: String,
    pub clipboard_monitor: bool,
    pub post_download_action: PostDownloadAction,
    pub auto_retry_network: bool,
    pub schedule_enabled: bool,
    pub schedule_start_hhmm: String,
    pub sound_on_complete: bool,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    #[serde(default = "default_true")]
    pub auto_open_completed: bool,
    #[serde(default)]
    pub custom_folder_rules: String,
    #[serde(default)]
    pub schedule_end_hhmm: String,
    #[serde(default = "default_max_auto_retries")]
    pub max_auto_retries: u8,
}

fn default_max_auto_retries() -> u8 {
    3
}

fn default_true() -> bool {
    true
}

fn default_ui_scale() -> f32 {
    1.0
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            settings_version: 3,
            language: AppLang::Tr,
            download_dir: crate::paths::default_download_dir().to_string_lossy().into_owned(),
            max_concurrent_downloads: 3,
            default_connections: 32,
            start_with_windows: true,
            speed_limit_kbps: 0,
            max_retries: 4,
            proxy_url: String::new(),
            custom_user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_string(),
            clipboard_monitor: false,
            post_download_action: PostDownloadAction::None,
            auto_retry_network: true,
            schedule_enabled: false,
            schedule_start_hhmm: "02:00".to_string(),
            sound_on_complete: true,
            ui_scale: 1.0,
            auto_open_completed: false,
            custom_folder_rules: String::new(),
            schedule_end_hhmm: String::new(),
            max_auto_retries: 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectedLink {
    pub url: String,
    pub file_name: String,
    pub host: String,
    pub kind: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickFolder {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    ListDownloads,
    GetDownload { id: String },
    Enqueue {
        url: String,
        file_name: Option<String>,
        destination_dir: Option<String>,
        connections: Option<u8>,
        auto_start: bool,
        referrer: Option<String>,
        cookies: Option<String>,
    },
    EnqueueBatch {
        urls: Vec<String>,
        destination_dir: Option<String>,
        connections: Option<u8>,
        auto_start: bool,
    },
    Pause { id: String },
    Resume { id: String },
    Cancel { id: String },
    Remove { id: String, delete_file: bool },
    RemoveAll { delete_file: bool },
    PauseAll,
    ResumeAll,
    ClearCompleted,
    RefreshUrl { id: String, new_url: String },
    ComputeHash { id: String },
    GetSettings,
    UpdateSettings { settings: AppSettings },
    CollectLinks { url: String },
    PickFolder,
    ListFolders { path: Option<String> },
    ShowUi,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong { version: String, active_count: usize },
    Downloads { items: Vec<DownloadItem>, total_speed_bps: f64 },
    Download { item: Option<DownloadItem> },
    Enqueued { item: DownloadItem },
    BatchEnqueued { count: usize },
    Settings { settings: AppSettings },
    Collected { links: Vec<CollectedLink>, source_title: Option<String> },
    Ok { message: String },
    PickedFolder { path: Option<String> },
    FolderList {
        current_path: String,
        parent_path: Option<String>,
        quick_folders: Vec<QuickFolder>,
        subfolders: Vec<String>,
    },
    HashResult { id: String, sha256: String },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_category_classifies_compound_and_audio() {
        assert_eq!(FileCategory::from_filename("backup.tar.gz"), FileCategory::Archives);
        assert_eq!(FileCategory::from_filename("archive.tar.xz"), FileCategory::Archives);
        assert_eq!(FileCategory::from_filename("track.flac"), FileCategory::Audio);
        assert_eq!(FileCategory::from_filename("setup.msi"), FileCategory::Programs);
        assert_eq!(FileCategory::from_filename("video.mkv"), FileCategory::Videos);
        assert_eq!(FileCategory::from_filename("report.pdf"), FileCategory::Documents);
    }

    #[test]
    fn ipc_get_download_roundtrip() {
        let req = IpcRequest::GetDownload {
            id: "abc-123".to_string(),
        };
        let json = serde_json::to_string(&req).expect("serialize request");
        let back: IpcRequest = serde_json::from_str(&json).expect("deserialize request");
        match back {
            IpcRequest::GetDownload { id } => assert_eq!(id, "abc-123"),
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn ipc_download_none_roundtrip() {
        let resp = IpcResponse::Download { item: None };
        let json = serde_json::to_string(&resp).expect("serialize response");
        let back: IpcResponse = serde_json::from_str(&json).expect("deserialize response");
        match back {
            IpcResponse::Download { item } => assert!(item.is_none()),
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn default_settings_has_positive_connections() {
        let s = AppSettings::default();
        assert!(s.default_connections >= 1);
        assert!(s.max_concurrent_downloads >= 1);
    }
}
