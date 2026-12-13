#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nova_collector::LinkCollector;
use nova_core::{QuickFolder, db_path, IpcRequest, IpcResponse, SqliteStore};
use nova_engine::DownloadManager;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, TrayIconBuilder, TrayIconEvent};

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn acquire_single_instance() -> bool {
    // Check if an existing NOVA Agent instance is already serving the Named Pipe
    nova_ipc::send_request_blocking(&IpcRequest::Ping).is_err()
}

#[cfg(windows)]
fn is_startup_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") {
        let val: Result<String, _> = run.get_value("NOVADownloadManagerAgent");
        return val.is_ok();
    }
    false
}

#[cfg(not(windows))]
fn is_startup_enabled() -> bool {
    false
}

#[cfg(windows)]
fn set_startup_enabled(enabled: bool) {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((run, _)) = hkcu.create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") {
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\" --background", exe.display());
                let _ = run.set_value("NOVADownloadManagerAgent", &cmd);
            }
        } else {
            let _ = run.delete_value("NOVADownloadManagerAgent");
        }
    }
}

#[cfg(not(windows))]
fn set_startup_enabled(_enabled: bool) {}

fn build_tray_icon() -> Icon {
    let w = 32u32;
    let h = 32u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 14.5 {
                let is_ring = dist >= 12.6;
                if is_ring {
                    rgba[idx] = 6;
                    rgba[idx + 1] = 182;
                    rgba[idx + 2] = 212;
                    rgba[idx + 3] = 255;
                } else {
                    rgba[idx] = 17;
                    rgba[idx + 1] = 27;
                    rgba[idx + 2] = 48;
                    rgba[idx + 3] = 255;
                }

                let in_stem = (14..=17).contains(&x) && (8..=18).contains(&y);
                let in_head = y >= 15 && y <= 23 && (dx.abs() <= (23.5 - y as f32));
                if in_stem || in_head {
                    rgba[idx] = if in_stem { 255 } else { 56 };
                    rgba[idx + 1] = if in_stem { 255 } else { 189 };
                    rgba[idx + 2] = if in_stem { 255 } else { 248 };
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    Icon::from_rgba(rgba, w, h).expect("tray icon rgba")
}

fn main() {
    if !acquire_single_instance() {
        return;
    }

    let store = Arc::new(SqliteStore::open(&db_path()).expect("SQLite açılamadı"));
    let manager = DownloadManager::new(Arc::clone(&store)).expect("DownloadManager başlatılamadı");
    let collector = Arc::new(LinkCollector::new().expect("LinkCollector başlatılamadı"));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio runtime");

    let last_ui_poll_ms = Arc::new(AtomicU64::new(0));
    let mgr_bg = Arc::clone(&manager);
    let col_bg = Arc::clone(&collector);
    let poll_bg = Arc::clone(&last_ui_poll_ms);
    let _bg_handle = std::thread::spawn(move || {
        rt.block_on(async move {
            mgr_bg.schedule_queue().await;

            let m = Arc::clone(&mgr_bg);
            let c = Arc::clone(&col_bg);
            let p = Arc::clone(&poll_bg);
            if nova_ipc::run_pipe_server(move |req| {
                let m = Arc::clone(&m);
                let c = Arc::clone(&c);
                let p = Arc::clone(&p);
                async move { handle_ipc(req, m, c, p).await }
            })
            .await.is_err() { std::process::exit(0); }
        });
    });

    // Build Windows System Tray
    let menu = Menu::new();
    let item_open = MenuItem::new("NOVA'yı Aç", true, None);
    let item_pause_all = MenuItem::new("Tümünü Duraklat", true, None);
    let item_resume_all = MenuItem::new("Tümünü Devam Ettir", true, None);
    let item_folder = MenuItem::new("İndirilenler Klasörü", true, None);
    let item_startup = CheckMenuItem::new("Windows ile Başlat", true, is_startup_enabled(), None);
    let item_exit = MenuItem::new("Çıkış", true, None);

    let _ = menu.append(&item_open);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_pause_all);
    let _ = menu.append(&item_resume_all);
    let _ = menu.append(&item_folder);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_startup);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_exit);

    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("NOVA Download Manager (Arka Plan Ajanı)")
        .with_icon(build_tray_icon())
        .build();

    let id_open = item_open.id().clone();
    let id_pause = item_pause_all.id().clone();
    let id_resume = item_resume_all.id().clone();
    let id_folder = item_folder.id().clone();
    let id_startup = item_startup.id().clone();
    let id_exit = item_exit.id().clone();

    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, PostQuitMessage, TranslateMessage, MSG, PM_REMOVE,
        };

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            unsafe {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == 0x0012 {
                        // WM_QUIT
                        return;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            if let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } = event
                {
                    let _ = nova_ipc::launch_ui_detached();
                }
            }

            if let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == id_open {
                    let _ = nova_ipc::launch_ui_detached();
                } else if event.id == id_pause {
                    let _ = nova_ipc::send_request_blocking(&IpcRequest::PauseAll);
                } else if event.id == id_resume {
                    let _ = nova_ipc::send_request_blocking(&IpcRequest::ResumeAll);
                } else if event.id == id_folder {
                    let dir = store.load_settings().download_dir;
                    let _ = open::that(dir);
                } else if event.id == id_startup {
                    let next = !is_startup_enabled();
                    set_startup_enabled(next);
                    item_startup.set_checked(next);
                } else if event.id == id_exit {
                    let _ = nova_ipc::send_request_blocking(&IpcRequest::Shutdown);
                    unsafe { PostQuitMessage(0) };
                    break;
                }
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[cfg(not(windows))]
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

async fn handle_ipc(
    req: IpcRequest,
    mgr: Arc<DownloadManager>,
    collector: Arc<LinkCollector>,
    last_ui_poll_ms: Arc<AtomicU64>,
) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong {
            version: env!("CARGO_PKG_VERSION").to_string(),
            active_count: mgr.active_count().await,
        },
        IpcRequest::ListDownloads => {
            last_ui_poll_ms.store(now_epoch_ms(), Ordering::Relaxed);
            let (items, total_speed_bps) = mgr.list_downloads().await;
            IpcResponse::Downloads {
                items,
                total_speed_bps,
            }
        }
        IpcRequest::Enqueue {
            url,
            file_name,
            destination_dir,
            connections,
            auto_start,
            referrer,
            cookies,
        } => match mgr
            .enqueue(
                url,
                file_name,
                destination_dir,
                connections,
                auto_start,
                referrer,
                cookies,
            )
            .await
        {
            Ok(item) => {
                if auto_start && now_epoch_ms().saturating_sub(last_ui_poll_ms.load(Ordering::Relaxed)) > 2500 {
                    let _ = nova_ipc::launch_detail_detached(&item.id, true);
                }
                IpcResponse::Enqueued { item }
            }
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::EnqueueBatch {
            urls,
            destination_dir,
            connections,
            auto_start,
        } => match mgr
            .enqueue_batch(urls, destination_dir, connections, auto_start)
            .await
        {
            Ok(count) => {
                if auto_start && count > 0 && now_epoch_ms().saturating_sub(last_ui_poll_ms.load(Ordering::Relaxed)) > 2500 {
                    let _ = nova_ipc::launch_ui_detached();
                }
                IpcResponse::BatchEnqueued { count }
            }
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::Pause { id } => {
            mgr.pause(&id).await;
            IpcResponse::Ok {
                message: "Duraklatıldı".to_string(),
            }
        }
        IpcRequest::Resume { id } => {
            mgr.resume(&id).await;
            IpcResponse::Ok {
                message: "Devam ettiriliyor".to_string(),
            }
        }
        IpcRequest::Cancel { id } => {
            mgr.cancel(&id).await;
            IpcResponse::Ok {
                message: "İptal edildi".to_string(),
            }
        }
        IpcRequest::Remove { id, delete_file } => {
            mgr.remove(&id, delete_file).await;
            IpcResponse::Ok {
                message: "Kaldırıldı".to_string(),
            }
        }
        IpcRequest::RemoveAll { delete_file } => {
            mgr.remove_all(delete_file).await;
            IpcResponse::Ok {
                message: "Tüm indirmeler silindi".to_string(),
            }
        }
        IpcRequest::PauseAll => {
            mgr.pause_all().await;
            IpcResponse::Ok {
                message: "Tümü duraklatıldı".to_string(),
            }
        }
        IpcRequest::ResumeAll => {
            mgr.resume_all().await;
            IpcResponse::Ok {
                message: "Tümü devam ettiriliyor".to_string(),
            }
        }
        IpcRequest::ClearCompleted => {
            mgr.clear_completed().await;
            IpcResponse::Ok {
                message: "Tamamlananlar temizlendi".to_string(),
            }
        }
        IpcRequest::RefreshUrl { id, new_url } => match mgr.refresh_url(&id, new_url).await {
            Ok(()) => IpcResponse::Ok {
                message: "Adres güncellendi ve kuyruğa alındı".to_string(),
            },
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::ComputeHash { id } => match mgr.compute_sha256(&id).await {
            Ok(sha256) => IpcResponse::HashResult { id, sha256 },
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::GetSettings => IpcResponse::Settings {
            settings: mgr.get_settings().await,
        },
        IpcRequest::UpdateSettings { settings } => {
            set_startup_enabled(settings.start_with_windows);
            match mgr.update_settings(settings).await {
                Ok(()) => IpcResponse::Ok {
                    message: "Ayarlar kaydedildi".to_string(),
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcRequest::CollectLinks { url } => match collector.collect(&url).await {
            Ok((links, source_title)) => IpcResponse::Collected {
                links,
                source_title,
            },
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::PickFolder => {
            let path = tokio::task::spawn_blocking(|| {
                rfd::FileDialog::new()
                    .pick_folder()
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .await
            .ok()
            .flatten();
            IpcResponse::PickedFolder { path }
        }
        IpcRequest::ListFolders { path } => {
            let settings = mgr.get_settings().await;
            let home = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| settings.download_dir.clone());
            let home_pb = std::path::PathBuf::from(&home);
            let mut quick_folders = vec![
                QuickFolder {
                    label: "İndirilenler".to_string(),
                    path: home_pb.join("Downloads").to_string_lossy().into_owned(),
                },
                QuickFolder {
                    label: "NOVA Klasörü".to_string(),
                    path: settings.download_dir.clone(),
                },
                QuickFolder {
                    label: "Masaüstü".to_string(),
                    path: home_pb.join("Desktop").to_string_lossy().into_owned(),
                },
                QuickFolder {
                    label: "Belgeler".to_string(),
                    path: home_pb.join("Documents").to_string_lossy().into_owned(),
                },
                QuickFolder {
                    label: "Videolar".to_string(),
                    path: home_pb.join("Videos").to_string_lossy().into_owned(),
                },
            ];
            // Deduplicate by path
            let mut seen = std::collections::HashSet::new();
            quick_folders.retain(|q| seen.insert(q.path.to_lowercase()));

            let target = path
                .filter(|p| !p.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(&settings.download_dir));
            let resolved = if target.is_dir() {
                target
            } else {
                std::path::PathBuf::from(&settings.download_dir)
            };
            let current_path = resolved.to_string_lossy().into_owned();
            let parent_path = resolved
                .parent()
                .map(|p| p.to_string_lossy().into_owned());
            let mut subfolders = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&resolved) {
                for entry in entries.flatten() {
                    if let Ok(ft) = entry.file_type() {
                        if ft.is_dir() {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            if !name.starts_with('.') && !name.starts_with('$') {
                                subfolders.push(name);
                            }
                        }
                    }
                }
            }
            subfolders.sort_by_key(|a| a.to_lowercase());
            subfolders.truncate(80);
            IpcResponse::FolderList {
                current_path,
                parent_path,
                quick_folders,
                subfolders,
            }
        }
        IpcRequest::ShowUi => {
            let _ = nova_ipc::launch_ui_detached();
            IpcResponse::Ok {
                message: "Arayüz açılıyor".to_string(),
            }
        }
        IpcRequest::Shutdown => {
            mgr.shutdown().await;
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(150));
                std::process::exit(0);
            });
            IpcResponse::Ok {
                message: "Kapatılıyor".to_string(),
            }
        }
    }
}
