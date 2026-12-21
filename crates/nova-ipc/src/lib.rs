use nova_core::{IpcRequest, IpcResponse, PIPE_NAME};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x00000008;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn find_sibling_exe(name: &str) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(name);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    let installed = nova_core::install_dir().join(name);
    if installed.exists() {
        return Some(installed);
    }
    None
}

pub fn launch_agent_detached() -> Result<(), String> {
    let exe = find_sibling_exe("nova-agent.exe")
        .ok_or_else(|| "nova-agent.exe bulunamadı".to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("--background");
    #[cfg(windows)]
    {
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Agent başlatılamadı: {e}"))
}

pub fn launch_ui_detached() -> Result<(), String> {
    let exe = find_sibling_exe("nova.exe")
        .ok_or_else(|| "nova.exe bulunamadı".to_string())?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        cmd.creation_flags(DETACHED_PROCESS);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Arayüz başlatılamadı: {e}"))
}

pub fn launch_detail_detached(id: &str, auto_close: bool) -> Result<(), String> {
    // Debounce rapid duplicate spawns (e.g. nova-agent + nova-app racing on the same download id)
    if auto_close {
        let safe_id: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let stamp_path = nova_core::data_dir().join(format!("popup_{safe_id}.stamp"));
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Ok(prev_txt) = std::fs::read_to_string(&stamp_path) {
            if let Ok(prev_ms) = prev_txt.trim().parse::<u64>() {
                if now_ms.saturating_sub(prev_ms) < 4000 {
                    return Ok(());
                }
            }
        }
        let _ = std::fs::write(&stamp_path, now_ms.to_string());
        if let Ok(entries) = std::fs::read_dir(nova_core::data_dir()) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("popup_") && name.ends_with(".stamp") {
                    if let Ok(txt) = std::fs::read_to_string(entry.path()) {
                        if let Ok(ts) = txt.trim().parse::<u64>() {
                            if now_ms.saturating_sub(ts) > 60_000 {
                                let _ = std::fs::remove_file(entry.path());
                            }
                        }
                    }
                }
            }
        }
    }

    let exe = find_sibling_exe("nova.exe")
        .ok_or_else(|| "nova.exe bulunamadı".to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("--detail").arg(id);
    if auto_close {
        cmd.arg("--auto");
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(DETACHED_PROCESS);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Detay penceresi başlatılamadı: {e}"))
}

pub fn send_request_blocking(req: &IpcRequest) -> Result<IpcResponse, String> {
    let payload = serde_json::to_string(req).map_err(|e| e.to_string())?;

    // Retry briefly if pipe is busy
    let mut last_err = String::new();
    for _ in 0..10 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(PIPE_NAME)
        {
            Ok(mut pipe) => {
                pipe.write_all(payload.as_bytes())
                    .and_then(|_| pipe.write_all(b"\n"))
                    .and_then(|_| pipe.flush())
                    .map_err(|e| format!("IPC yazma hatası: {e}"))?;

                let mut reader = BufReader::new(pipe);
                let mut line = String::new();
                reader
                    .read_line(&mut line)
                    .map_err(|e| format!("IPC okuma hatası: {e}"))?;
                return serde_json::from_str::<IpcResponse>(line.trim())
                    .map_err(|e| format!("IPC JSON hatası: {e}"));
            }
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    }

    Err(format!("Agent bağlantısı kurulamadı: {last_err}"))
}

pub fn ensure_agent_and_send(req: &IpcRequest) -> Result<IpcResponse, String> {
    if let Ok(resp) = send_request_blocking(req) {
        return Ok(resp);
    }
    launch_agent_detached()?;
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(120));
        if let Ok(resp) = send_request_blocking(req) {
            return Ok(resp);
        }
    }
    Err("NOVA Agent başlatıldı ancak yanıt vermedi".to_string())
}

#[cfg(windows)]
pub async fn run_pipe_server<F, Fut>(handler: F) -> Result<(), String>
where
    F: Fn(IpcRequest) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = IpcResponse> + Send,
{
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
    use tokio::net::windows::named_pipe::ServerOptions;

    let handler = Arc::new(handler);
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(PIPE_NAME)
        .map_err(|e| format!("NamedPipe sunucusu başlatılamadı: {e}"))?;

    loop {
        server
            .connect()
            .await
            .map_err(|e| format!("NamedPipe bağlantı hatası: {e}"))?;

        let connected = server;
        server = ServerOptions::new()
            .create(PIPE_NAME)
            .map_err(|e| format!("NamedPipe yeniden oluşturulamadı: {e}"))?;

        let h = Arc::clone(&handler);
        tokio::spawn(async move {
            let (read_half, mut write_half) = tokio::io::split(connected);
            let mut reader = AsyncBufReader::new(read_half);
            const MAX_IPC_LINE_BYTES: usize = 16 * 1024 * 1024;
            let mut line = String::new();
            let mut limited = tokio::io::AsyncReadExt::take(reader, MAX_IPC_LINE_BYTES as u64);
            if limited.read_line(&mut line).await.is_ok() && !line.trim().is_empty() {
                let resp = match serde_json::from_str::<IpcRequest>(line.trim()) {
                    Ok(req) => h(req).await,
                    Err(e) => IpcResponse::Error {
                        message: format!("Geçersiz istek: {e}"),
                    },
                };
                if let Ok(out) = serde_json::to_string(&resp) {
                    let _ = write_half.write_all(out.as_bytes()).await;
                    let _ = write_half.write_all(b"\n").await;
                    let _ = write_half.flush().await;
                }
            }
        });
    }
}

#[cfg(not(windows))]
pub async fn run_pipe_server<F, Fut>(_handler: F) -> Result<(), String>
where
    F: Fn(IpcRequest) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = IpcResponse> + Send,
{
    Err("NamedPipe sunucusu yalnızca Windows'ta desteklenir".to_string())
}
