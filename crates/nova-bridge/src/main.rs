use nova_core::{IpcRequest, IpcResponse, QuickFolder};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrowserMessage {
    action: String,
    url: Option<String>,
    urls: Option<Vec<String>>,
    file_name: Option<String>,
    destination_dir: Option<String>,
    connections: Option<u8>,
    auto_start: Option<bool>,
    referrer: Option<String>,
    cookies: Option<String>,
    path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowserReply {
    ok: bool,
    accepted: bool,
    agent_connected: bool,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    queued_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quick_folders: Option<Vec<QuickFolder>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subfolders: Option<Vec<String>>,
}

fn read_native_message() -> io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    let mut stdin = io::stdin().lock();
    match stdin.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > 16 * 1024 * 1024 {
        return Ok(None);
    }
    let mut payload = vec![0u8; len];
    stdin.read_exact(&mut payload)?;
    Ok(Some(payload))
}

fn write_native_message(reply: &BrowserReply) -> io::Result<()> {
    let json = serde_json::to_vec(reply)
        .unwrap_or_else(|_| b"{\"ok\":false,\"accepted\":false,\"agentConnected\":false}".to_vec());
    let len = (json.len() as u32).to_le_bytes();
    let mut stdout = io::stdout().lock();
    stdout.write_all(&len)?;
    stdout.write_all(&json)?;
    stdout.flush()
}

fn main() {
    while let Ok(Some(bytes)) = read_native_message() {
        let reply = match serde_json::from_slice::<BrowserMessage>(&bytes) {
            Ok(msg) => handle_browser_msg(msg),
            Err(e) => BrowserReply {
                ok: false,
                accepted: false,
                agent_connected: false,
                message: format!("Geçersiz mesaj: {e}"),
                active_count: None,
                queued_count: None,
                path: None,
                parent_path: None,
                quick_folders: None,
                subfolders: None,
            },
        };
        if write_native_message(&reply).is_err() {
            break;
        }
    }
}

fn handle_browser_msg(msg: BrowserMessage) -> BrowserReply {
    let req = match msg.action.as_str() {
        "ping" => IpcRequest::Ping,
        "enqueue" => IpcRequest::Enqueue {
            url: msg.url.unwrap_or_default(),
            file_name: msg.file_name,
            destination_dir: msg.destination_dir,
            connections: msg.connections,
            auto_start: msg.auto_start.unwrap_or(true),
            referrer: msg.referrer,
            cookies: msg.cookies,
        },
        "enqueue_batch" => IpcRequest::EnqueueBatch {
            urls: msg.urls.unwrap_or_default(),
            destination_dir: msg.destination_dir,
            connections: msg.connections,
            auto_start: msg.auto_start.unwrap_or(true),
        },
        "pick_folder" => IpcRequest::PickFolder,
        "list_folders" => IpcRequest::ListFolders { path: msg.path },
        "show_ui" => IpcRequest::ShowUi,
        other => {
            return BrowserReply {
                ok: false,
                accepted: false,
                agent_connected: true,
                message: format!("Bilinmeyen eylem: {other}"),
                active_count: None,
                queued_count: None,
                path: None,
                parent_path: None,
                quick_folders: None,
                subfolders: None,
            };
        }
    };

    match nova_ipc::ensure_agent_and_send(&req) {
        Ok(IpcResponse::Pong {
            version,
            active_count,
        }) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message: format!("NOVA Agent v{version} hazır"),
            active_count: Some(active_count),
            queued_count: None,
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(IpcResponse::Enqueued { item }) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message: format!("{} kuyruğa eklendi", item.file_name),
            active_count: None,
            queued_count: Some(1),
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(IpcResponse::BatchEnqueued { count }) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message: format!("{count} bağlantı eklendi"),
            active_count: None,
            queued_count: Some(count),
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(IpcResponse::FolderList {
            current_path,
            parent_path,
            quick_folders,
            subfolders,
        }) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message: "Klasörler listelendi".to_string(),
            active_count: None,
            queued_count: None,
            path: Some(current_path),
            parent_path,
            quick_folders: Some(quick_folders),
            subfolders: Some(subfolders),
        },
        Ok(IpcResponse::PickedFolder { path }) => BrowserReply {
            ok: true,
            accepted: path.is_some(),
            agent_connected: true,
            message: "Klasör seçildi".to_string(),
            active_count: None,
            queued_count: None,
            path,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(IpcResponse::Ok { message }) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message,
            active_count: None,
            queued_count: None,
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(IpcResponse::Error { message }) => BrowserReply {
            ok: false,
            accepted: false,
            agent_connected: true,
            message,
            active_count: None,
            queued_count: None,
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Ok(_) => BrowserReply {
            ok: true,
            accepted: true,
            agent_connected: true,
            message: "Tamam".to_string(),
            active_count: None,
            queued_count: None,
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
        Err(e) => BrowserReply {
            ok: false,
            accepted: false,
            agent_connected: false,
            message: e,
            active_count: None,
            queued_count: None,
            path: None,
            parent_path: None,
            quick_folders: None,
            subfolders: None,
        },
    }
}
