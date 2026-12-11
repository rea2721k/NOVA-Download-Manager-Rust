use std::path::PathBuf;

pub const APP_NAME: &str = "NOVA Download Manager";
pub const PIPE_NAME: &str = r"\\.\pipe\NOVA_Download_Manager_Agent_IPC";
pub const AGENT_MUTEX_NAME: &str = "Local\\NOVA_Download_Manager_Agent_Mutex";
pub const NATIVE_HOST_NAME: &str = "com.nova.downloadmanager";
pub const CHROMIUM_EXTENSION_ID: &str = "ekoplfpilnjomocakffgighaomhilhgp";
pub const FIREFOX_EXTENSION_ID: &str = "nova-dm@novadownloadmanager.local";

pub fn data_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("NOVA").join("DownloadManager");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn db_path() -> PathBuf {
    data_dir().join("nova.db")
}

pub fn default_download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| data_dir().join("Downloads"))
}

pub fn install_dir() -> PathBuf {
    data_dir()
}
