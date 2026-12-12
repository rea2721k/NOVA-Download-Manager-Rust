use crate::models::{AppSettings, DownloadItem, DownloadStatus};
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;

pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path).map_err(|e| format!("SQLite açılış hatası: {e}"))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                payload TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("SQLite şema hatası: {e}"))?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn load_downloads(&self) -> Vec<DownloadItem> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare("SELECT payload FROM downloads ORDER BY created_at DESC") else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for row in rows.flatten() {
            if let Ok(mut item) = serde_json::from_str::<DownloadItem>(&row) {
                // Recover interrupted active downloads as Paused on cold start
                if matches!(item.status, DownloadStatus::Downloading | DownloadStatus::Probing) {
                    item.status = DownloadStatus::Paused;
                    item.speed_bps = 0.0;
                    item.eta_seconds = None;
                }
                items.push(item);
            }
        }
        items
    }

    pub fn upsert_download(&self, item: &DownloadItem) -> Result<(), String> {
        let json = serde_json::to_string(item).map_err(|e| e.to_string())?;
        let created = item.created_at.to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO downloads (id, payload, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![item.id, json, created],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_download(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn load_settings(&self) -> AppSettings {
        let Ok(conn) = self.conn.lock() else {
            return AppSettings::default();
        };
        let res: Result<String, _> =
            conn.query_row("SELECT payload FROM settings WHERE id = 1", [], |r| r.get(0));
        match res {
            Ok(json) => {
                // If older v1 JSON didn't have settings_version, default is 0 via serde(default) or we check raw
                let raw_has_v2 = json.contains("settings_version");
                let mut loaded: AppSettings = serde_json::from_str(&json).unwrap_or_default();
                if !raw_has_v2 || loaded.settings_version < 2 {
                    if loaded.default_connections < 16 {
                        loaded.default_connections = 24;
                    }
                    loaded.settings_version = 2;
                    drop(conn);
                    let _ = self.save_settings(&loaded);
                }
                loaded
            }
            Err(_) => AppSettings::default(),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO settings (id, payload) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
