#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod logo_rgba;
mod theme;
mod widgets;

use eframe::egui;
use egui::{Color32, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use nova_core::{
    data_dir, format_bytes, format_eta_lang, format_speed, install_dir, AppLang, AppSettings, CollectedLink,
    DownloadItem, DownloadStatus, FileCategory, IpcRequest, IpcResponse, PostDownloadAction, SegmentState,
};
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use widgets::{NavIcon, ToolbarIcon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavFilter {
    All,
    Active,
    Completed,
    Paused,
    Failed,
    CatArchives,
    CatPrograms,
    CatVideos,
    CatDocuments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveModal {
    None,
    AddUrl,
    BatchUrls,
    LinkCollector,
    SegmentDetail,
    Extensions,
    Settings,
    RefreshUrl,
    HashCheck,
    Shortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Default,
    Name,
    Size,
    Status,
    Speed,
    Eta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    ConnectionSpeed,
    NetworkProxy,
    BrowserSystem,
}

enum WorkerCmd {
    Refresh,
    RefreshOne(String),
    Send(IpcRequest),
    Collect(String),
    CheckUpdate { silent: bool },
    InstallUpdate(String),
}

enum WorkerEvent {
    Downloads {
        items: Vec<DownloadItem>,
        total_speed: f64,
        connected: bool,
    },
    SingleDownload {
        item: Option<DownloadItem>,
        connected: bool,
    },
    Settings(AppSettings),
    Collected {
        links: Vec<CollectedLink>,
        title: Option<String>,
    },
    CollectFailed(String),
    StatusToast(String, bool),
    HashComputed { id: String, sha256: String },
    UpdateChecked {
        latest: Option<(String, String)>,
        error: Option<String>,
        silent: bool,
    },
    UpdateReadyToRestart,
}

struct NovaApp {
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,
    items: Vec<DownloadItem>,
    total_speed: f64,
    speed_history: VecDeque<f64>,
    agent_connected: bool,
    settings: AppSettings,

    filter: NavFilter,
    search: String,
    search_focus_req: bool,
    modal: ActiveModal,
    settings_tab: SettingsTab,
    selected_id: Option<String>,

    add_url: String,
    add_name: String,
    add_dir: String,
    add_conns: u8,
    add_auto_start: bool,
    add_referrer: String,
    add_cookies: String,

    batch_text: String,
    batch_dir: String,
    batch_conns: u8,
    batch_auto_start: bool,

    collector_url: String,
    collector_filter: String,
    collector_dir: String,
    collector_busy: bool,
    collector_searched: bool,
    collector_error: Option<String>,
    collector_title: Option<String>,
    collector_links: Vec<CollectedLink>,

    sort_col: SortCol,
    sort_asc: bool,

    refresh_id: String,
    refresh_url_input: String,

    hash_target_id: String,
    hash_target_name: String,
    hash_computed: Option<String>,
    hash_expected: String,
    hash_busy: bool,

    last_clip_check: Instant,
    last_clip_text: String,
    prev_active_ids: HashSet<String>,

    confirm_delete_all: bool,
    show_kpi_cards: bool,
    show_part_info: bool,
    add_folder_dropdown: u8,
    add_browse_path: String,
    add_settings_open: bool,

    known_ids: HashSet<String>,
    initial_sync_done: bool,
    update_available: Option<(String, String)>,
    update_checking: bool,
    update_downloading: bool,
    update_ready_restart: bool,
    update_status_msg: Option<String>,
    toast: Option<(String, bool, Instant)>,
    logo_texture: Option<egui::TextureHandle>,
    last_poll: Instant,
}

impl NovaApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_nova_theme(&cc.egui_ctx);
        let logo_img = egui::ColorImage::from_rgba_unmultiplied(
            [logo_rgba::LOGO_SIZE, logo_rgba::LOGO_SIZE],
            logo_rgba::LOGO_RGBA,
        );
        let logo_texture = Some(cc.egui_ctx.load_texture(
            "nova_prism_logo",
            logo_img,
            egui::TextureOptions::LINEAR,
        ));

        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let ctx_clone = cc.egui_ctx.clone();

        std::thread::spawn(move || worker_loop(cmd_rx, evt_tx, ctx_clone));

        let _ = cmd_tx.send(WorkerCmd::Send(IpcRequest::GetSettings));
        let _ = cmd_tx.send(WorkerCmd::Refresh);
        let _ = cmd_tx.send(WorkerCmd::CheckUpdate { silent: true });

        let default_dir = nova_core::default_download_dir().to_string_lossy().into_owned();
        Self {
            cmd_tx,
            evt_rx,
            items: Vec::new(),
            total_speed: 0.0,
            speed_history: VecDeque::from(vec![0.0; 48]),
            agent_connected: false,
            settings: AppSettings::default(),
            filter: NavFilter::All,
            search: String::new(),
            search_focus_req: false,
            modal: ActiveModal::None,
            settings_tab: SettingsTab::General,
            selected_id: None,
            add_url: String::new(),
            add_name: String::new(),
            add_dir: default_dir.clone(),
            add_conns: 24,
            add_auto_start: true,
            add_referrer: String::new(),
            add_cookies: String::new(),
            batch_text: String::new(),
            batch_dir: default_dir.clone(),
            batch_conns: 24,
            batch_auto_start: true,
            collector_url: String::new(),
            collector_filter: String::new(),
            collector_dir: default_dir,
            collector_busy: false,
            collector_searched: false,
            collector_error: None,
            collector_title: None,
            collector_links: Vec::new(),
            sort_col: SortCol::Default,
            sort_asc: true,
            refresh_id: String::new(),
            refresh_url_input: String::new(),
            hash_target_id: String::new(),
            hash_target_name: String::new(),
            hash_computed: None,
            hash_expected: String::new(),
            hash_busy: false,
            last_clip_check: Instant::now(),
            last_clip_text: String::new(),
            prev_active_ids: HashSet::new(),
            confirm_delete_all: false,
            show_kpi_cards: false,
            show_part_info: true,
            add_folder_dropdown: 0,
            add_browse_path: String::new(),
            add_settings_open: false,

            known_ids: HashSet::new(),
            initial_sync_done: false,
            update_available: None,
            update_checking: false,
            update_downloading: false,
            update_ready_restart: false,
            update_status_msg: None,
            toast: None,
            logo_texture,
            last_poll: Instant::now(),
        }
    }

    fn process_events(&mut self) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Downloads {
                    items,
                    total_speed,
                    connected,
                } => {
                    for it in &items {
                        if it.status == DownloadStatus::Completed && self.prev_active_ids.contains(&it.id) {
                            let msg = match self.settings.language {
                                AppLang::Tr => format!("Tamamlandı: {}", it.file_name),
                                AppLang::En => format!("Completed: {}", it.file_name),
                            };
                            self.toast = Some((msg, false, Instant::now()));
                            if self.settings.sound_on_complete {
                                play_completion_sound();
                            }
                        }
                    }
                    let newly_started_id = if !self.initial_sync_done {
                        self.initial_sync_done = true;
                        let now_utc = chrono::Utc::now();
                        items
                            .iter()
                            .find(|i| {
                                matches!(i.status, DownloadStatus::Downloading | DownloadStatus::Probing)
                                    && (now_utc - i.created_at).num_seconds().abs() <= 25
                            })
                            .map(|i| i.id.clone())
                    } else {
                        items
                            .iter()
                            .find(|i| {
                                matches!(i.status, DownloadStatus::Downloading | DownloadStatus::Probing)
                                    && !self.known_ids.contains(&i.id)
                            })
                            .map(|i| i.id.clone())
                    };
                    if let Some(new_id) = newly_started_id {
                        self.selected_id = Some(new_id.clone());
                        let _ = nova_ipc::launch_detail_detached(&new_id, true);
                    }
                    self.known_ids = items.iter().map(|i| i.id.clone()).collect();
                    self.prev_active_ids = items
                        .iter()
                        .filter(|i| i.status.is_active())
                        .map(|i| i.id.clone())
                        .collect();
                    self.items = items;
                    self.total_speed = total_speed;
                    self.agent_connected = connected;
                    if self.speed_history.len() >= 48 {
                        self.speed_history.pop_front();
                    }
                    self.speed_history.push_back(total_speed);
                }
                WorkerEvent::Settings(s) => {
                    self.add_dir = s.download_dir.clone();
                    self.add_conns = s.default_connections;
                    self.batch_dir = s.download_dir.clone();
                    self.batch_conns = s.default_connections;
                    self.collector_dir = s.download_dir.clone();
                    self.settings = s;
                }
                WorkerEvent::Collected { links, title } => {
                    self.collector_busy = false;
                    self.collector_searched = true;
                    self.collector_error = None;
                    self.collector_links = links;
                    self.collector_title = title;
                }
                WorkerEvent::CollectFailed(err) => {
                    self.collector_busy = false;
                    self.collector_searched = true;
                    self.collector_error = Some(err.clone());
                    self.toast = Some((err, true, Instant::now()));
                }
                WorkerEvent::StatusToast(msg, is_err) => {
                    self.collector_busy = false;
                    self.hash_busy = false;
                    self.toast = Some((msg, is_err, Instant::now()));
                }
                WorkerEvent::UpdateChecked { latest, error, silent } => {
                    self.update_checking = false;
                    let lang = self.settings.language;
                    if let Some(err) = error {
                        self.update_status_msg = Some(err.clone());
                        if !silent {
                            self.toast = Some((err, true, Instant::now()));
                        }
                    } else if let Some((tag, url)) = latest {
                        let msg = match lang {
                            AppLang::Tr => format!("Yeni sürüm hazır: {tag}"),
                            AppLang::En => format!("New version available: {tag}"),
                        };
                        self.update_available = Some((tag, url));
                        self.update_status_msg = Some(msg.clone());
                        if !silent {
                            self.toast = Some((msg, false, Instant::now()));
                        }
                    } else {
                        let msg = match lang {
                            AppLang::Tr => format!("Güncel ({})", current_app_tag()),
                            AppLang::En => format!("Up to date ({})", current_app_tag()),
                        };
                        self.update_available = None;
                        self.update_status_msg = Some(msg.clone());
                        if !silent {
                            self.toast = Some((msg, false, Instant::now()));
                        }
                    }
                }
                WorkerEvent::SingleDownload { .. } => {}
                WorkerEvent::UpdateReadyToRestart => {
                    self.update_downloading = false;
                    self.update_ready_restart = true;
                }
                WorkerEvent::HashComputed { id, sha256 } => {
                    if self.hash_target_id == id {
                        self.hash_computed = Some(sha256);
                        self.hash_busy = false;
                    }
                }
            }
        }

        if let Some((_, _, at)) = self.toast {
            if at.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.modal != ActiveModal::None {
            self.modal = ActiveModal::None;
            return;
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::N)) {
            self.modal = ActiveModal::AddUrl;
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::B)) {
            self.modal = ActiveModal::BatchUrls;
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::L)) {
            self.modal = ActiveModal::LinkCollector;
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::F)) {
            self.search_focus_req = true;
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
            self.modal = ActiveModal::Shortcuts;
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            let _ = self.cmd_tx.send(WorkerCmd::Refresh);
            self.toast = Some((
                tr(self.settings.language, "Liste yenilendi.", "List refreshed.").to_string(),
                false,
                Instant::now(),
            ));
            return;
        }

        if self.modal == ActiveModal::None && !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
                let delete_file = ctx.input(|i| i.modifiers.shift);
                if let Some(sel) = self.selected_item().cloned() {
                    let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Remove {
                        id: sel.id,
                        delete_file,
                    }));
                    self.selected_id = None;
                }
            } else if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                if let Some(sel) = self.selected_item().cloned() {
                    if matches!(
                        sel.status,
                        DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                    ) {
                        let _ = self
                            .cmd_tx
                            .send(WorkerCmd::Send(IpcRequest::Resume { id: sel.id }));
                    } else if sel.status != DownloadStatus::Completed {
                        let _ = self
                            .cmd_tx
                            .send(WorkerCmd::Send(IpcRequest::Pause { id: sel.id }));
                    }
                }
            } else if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(sel) = self.selected_item().cloned() {
                    if sel.status == DownloadStatus::Completed {
                        open::that(sel.full_path());
                    } else {
                        let _ = nova_ipc::launch_detail_detached(&sel.id, false);
                    }
                }
            }
        }
    }

    fn poll_clipboard(&mut self) {
        if !self.settings.clipboard_monitor || self.last_clip_check.elapsed() < Duration::from_millis(1200) {
            return;
        }
        self.last_clip_check = Instant::now();
        let Ok(mut cb) = arboard::Clipboard::new() else {
            return;
        };
        let Ok(text) = cb.get_text() else {
            return;
        };
        let trimmed = text.trim();
        if trimmed == self.last_clip_text || trimmed.len() > 1024 || trimmed.contains('\n') {
            return;
        }
        self.last_clip_text = trimmed.to_string();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        let looks_downloadable = [
            ".zip", ".rar", ".7z", ".tar", ".gz", ".xz", ".iso", ".exe", ".msi", ".apk", ".bin", ".dmg", ".mp4", ".mkv", ".pdf",
            "fuckingfast.co", "pixeldrain.com", "gofile.io", "mediafire.com", "buzzheavier.com",
            "1fichier.com", "mega.nz", "krakenfiles.com", "vikingfile.com", "qiwi.gg", "datanodes.to", "ddownload.com", "rapidgator.net",
        ]
        .iter()
        .any(|k| lower.contains(k));
        if looks_downloadable && self.modal == ActiveModal::None {
            self.add_url = trimmed.to_string();
            self.add_name.clear();
            self.modal = ActiveModal::AddUrl;
            self.toast = Some((tr(self.settings.language, "Panodan indirme bağlantısı algılandı.", "Download URL detected from clipboard.").into(), false, Instant::now()));
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let mut collected_text = String::new();
        for file in dropped {
            if let Some(bytes) = file.bytes {
                collected_text.push_str(&String::from_utf8_lossy(&bytes));
                collected_text.push('\n');
            } else if let Some(path) = file.path {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    collected_text.push_str(&content);
                    collected_text.push('\n');
                }
            }
        }
        let urls = extract_http_urls(&collected_text);
        if !urls.is_empty() {
            self.batch_text = urls.join("\n");
            self.modal = ActiveModal::BatchUrls;
            self.toast = Some((
                format!("{} URL {}", urls.len(), tr(self.settings.language, "bırakılan dosyadan algılandı.", "detected from dropped file.")),
                false,
                Instant::now(),
            ));
        }
    }

    fn start_collector_search(&mut self) {
        let u = self.collector_url.trim().to_string();
        if u.is_empty() || self.collector_busy {
            return;
        }
        self.collector_busy = true;
        self.collector_searched = false;
        self.collector_error = None;
        self.collector_title = None;
        self.collector_links.clear();
        let _ = self.cmd_tx.send(WorkerCmd::Collect(u));
    }

    fn filtered_items(&self) -> Vec<&DownloadItem> {
        let q = self.search.trim().to_ascii_lowercase();
        self.items
            .iter()
            .filter(|item| {
                let matches_nav = match self.filter {
                    NavFilter::All => true,
                    NavFilter::Active => {
                        item.status.is_active() || item.status == DownloadStatus::Queued
                    }
                    NavFilter::Completed => item.status == DownloadStatus::Completed,
                    NavFilter::Paused => item.status == DownloadStatus::Paused,
                    NavFilter::Failed => {
                        matches!(item.status, DownloadStatus::Failed | DownloadStatus::Cancelled)
                    }
                    NavFilter::CatArchives => item.category() == FileCategory::Archives,
                    NavFilter::CatPrograms => item.category() == FileCategory::Programs,
                    NavFilter::CatVideos => item.category() == FileCategory::Videos,
                    NavFilter::CatDocuments => item.category() == FileCategory::Documents,
                };
                if !matches_nav {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                item.file_name.to_ascii_lowercase().contains(&q)
                    || item.source_host.to_ascii_lowercase().contains(&q)
                    || item.url.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    fn selected_item(&self) -> Option<&DownloadItem> {
        let id = self.selected_id.as_deref()?;
        self.items.iter().find(|i| i.id == id)
    }
}

impl eframe::App for NovaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        {
            use std::sync::atomic::{AtomicU8, Ordering};
            static CENTER_TRIES: AtomicU8 = AtomicU8::new(0);
            let tries = CENTER_TRIES.load(Ordering::Relaxed);
            if tries < 10 {
                CENTER_TRIES.store(tries + 1, Ordering::Relaxed);
                if force_center_on_primary_monitor("NOVA Download Manager", ctx) {
                    if tries >= 6 {
                        CENTER_TRIES.store(10, Ordering::Relaxed);
                    }
                }
            }
        }
        self.process_events();
        if self.update_ready_restart {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.handle_shortcuts(ctx);
        self.handle_dropped_files(ctx);
        ctx.set_zoom_factor(self.settings.ui_scale.clamp(0.85, 1.35));
        self.poll_clipboard();

        if self.last_poll.elapsed() >= Duration::from_millis(350) {
            self.last_poll = Instant::now();
            let _ = self.cmd_tx.send(WorkerCmd::Refresh);
        }
        ctx.request_repaint_after(Duration::from_millis(350));

        // 1. Sleek ABDM Command Bar
        egui::TopBottomPanel::top("nova_ribbon")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| {
                let sel = self.selected_item().cloned();
                let can_resume = sel.as_ref().is_some_and(|i| {
                    matches!(
                        i.status,
                        DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                    )
                });
                let can_pause = sel.as_ref().is_some_and(|i| {
                    matches!(
                        i.status,
                        DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
                    )
                });
                let lang = self.settings.language;

                ui.horizontal(|ui| {
                    widgets::draw_nova_logo_tex(ui, self.logo_texture.as_ref(), 38.0);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("NOVA").size(16.5).strong().color(theme::TEXT_PRIMARY));
                            ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).size(11.0).strong().color(theme::ACCENT_CYAN));
                        });
                        ui.label(
                            RichText::new(format!("{}x TURBO", self.settings.default_connections))
                                .size(10.0)
                                .strong()
                                .color(theme::ACCENT_CYAN),
                        );
                    });
                    ui.add_space(12.0);

                    egui::Frame::new()
                        .fill(theme::BG_INPUT)
                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if widgets::segmented_tab_pill(ui, tr(lang, "Tümü", "All"), self.filter == NavFilter::All).clicked() {
                                    self.filter = NavFilter::All;
                                }
                                if widgets::segmented_tab_pill(ui, tr(lang, "Aktif", "Active"), self.filter == NavFilter::Active).clicked() {
                                    self.filter = NavFilter::Active;
                                }
                                if widgets::segmented_tab_pill(ui, tr(lang, "Tamamlanan", "Completed"), self.filter == NavFilter::Completed).clicked() {
                                    self.filter = NavFilter::Completed;
                                }
                                if widgets::segmented_tab_pill(ui, tr(lang, "Duraklatılan", "Paused"), self.filter == NavFilter::Paused).clicked() {
                                    self.filter = NavFilter::Paused;
                                }
                            });
                        });

                    ui.add_space(10.0);

                    if widgets::gradient_outline_button(
                        ui,
                        tr(lang, "+ URL Ekle", "+ Add URL"),
                        Vec2::new(108.0, 34.0),
                    )
                    .on_hover_text(tr(lang, "Yeni indirme bağlantısı ekle (Ctrl+N)", "Add new download URL (Ctrl+N)"))
                    .clicked()
                    {
                        self.modal = ActiveModal::AddUrl;
                    }

                    ui.add_space(4.0);
                    if widgets::icon_tile_button(ui, ToolbarIcon::Resume, theme::SUCCESS, 34.0, can_resume)
                        .on_hover_text(tr(lang, "Seçili indirmeyi başlat / devam ettir (Boşluk)", "Resume selected download (Space)"))
                        .clicked()
                    {
                        if let Some(item) = &sel {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: item.id.clone() }));
                        }
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::Pause, theme::WARNING, 34.0, can_pause)
                        .on_hover_text(tr(lang, "Seçili indirmeyi duraklat (Boşluk)", "Pause selected download (Space)"))
                        .clicked()
                    {
                        if let Some(item) = &sel {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Pause { id: item.id.clone() }));
                        }
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::ResumeAll, theme::SUCCESS, 34.0, !self.items.is_empty())
                        .on_hover_text(tr(lang, "Tümünü Başlat", "Start All"))
                        .clicked()
                    {
                        let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::ResumeAll));
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::PauseAll, theme::WARNING, 34.0, !self.items.is_empty())
                        .on_hover_text(tr(lang, "Tümünü Duraklat", "Pause All"))
                        .clicked()
                    {
                        let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::PauseAll));
                    }

                    toolbar_divider(ui);

                    if widgets::icon_tile_button(ui, ToolbarIcon::Batch, theme::ACCENT_CYAN, 34.0, true)
                        .on_hover_text(tr(lang, "Toplu URL Ekle (Ctrl+B)", "Batch URLs (Ctrl+B)"))
                        .clicked()
                    {
                        self.modal = ActiveModal::BatchUrls;
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::Collector, theme::PURPLE, 34.0, true)
                        .on_hover_text(tr(lang, "Link Collector (Ctrl+L)", "Link Collector (Ctrl+L)"))
                        .clicked()
                    {
                        self.modal = ActiveModal::LinkCollector;
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::Extension, theme::ACCENT_CYAN, 34.0, true)
                        .on_hover_text(tr(lang, "Tarayıcı Eklentileri", "Browser Extensions"))
                        .clicked()
                    {
                        self.modal = ActiveModal::Extensions;
                    }
                    if widgets::icon_tile_button(ui, ToolbarIcon::Settings, theme::TEXT_PRIMARY, 34.0, true)
                        .on_hover_text(tr(lang, "Ayarlar", "Settings"))
                        .clicked()
                    {
                        let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::GetSettings));
                        self.modal = ActiveModal::Settings;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let lang_lbl = match self.settings.language {
                            AppLang::Tr => "TR",
                            AppLang::En => "EN",
                        };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(lang_lbl).size(11.5).strong().color(theme::TEXT_PRIMARY))
                                    .fill(theme::BG_CARD_ELEVATED)
                                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(36.0, 32.0)),
                            )
                            .on_hover_text("Dil değiştir / Switch Language (TR / EN)")
                            .clicked()
                        {
                            self.settings.language = match self.settings.language {
                                AppLang::Tr => AppLang::En,
                                AppLang::En => AppLang::Tr,
                            };
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::UpdateSettings {
                                settings: self.settings.clone(),
                            }));
                        }
                        if let Some((ref tag, ref url)) = self.update_available.clone() {
                            let lbl = if self.update_downloading {
                                tr(lang, "İndiriliyor...", "Downloading...").to_string()
                            } else {
                                format!("⬆ {} ({tag})", tr(lang, "Güncelle", "Update"))
                            };
                            if widgets::gradient_outline_button(ui, &lbl, Vec2::new(118.0, 28.0)).clicked()
                                && !self.update_downloading
                            {
                                self.update_downloading = true;
                                let _ = self.cmd_tx.send(WorkerCmd::InstallUpdate(url.clone()));
                            }
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("?").size(12.0).strong().color(theme::TEXT_SECONDARY))
                                    .fill(theme::BG_CARD_ELEVATED)
                                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(28.0, 32.0)),
                            )
                            .on_hover_text(tr(lang, "Klavye Kısayolları (F1)", "Keyboard Shortcuts (F1)"))
                            .clicked()
                        {
                            self.modal = ActiveModal::Shortcuts;
                        }
                        if !self.search.is_empty() {
                            if ui.small_button("✕").on_hover_text("Aramayı Temizle / Clear Search").clicked() {
                                self.search.clear();
                            }
                            let matched_cnt = self.filtered_items().len();
                            ui.label(
                                RichText::new(format!("{}/{}", matched_cnt, self.items.len()))
                                    .size(11.0)
                                    .color(theme::ACCENT_CYAN),
                            );
                        }
                        let hint = tr(self.settings.language, "Dosya veya site ara...", "Search file or host...");
                        let search_w = (ui.available_width() * 0.24).clamp(125.0, 210.0);
                        let search_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.search)
                                .hint_text(hint)
                                .desired_width(search_w)
                                .margin(Margin::symmetric(12, 8)),
                        );
                        if self.search_focus_req {
                            search_resp.request_focus();
                            self.search_focus_req = false;
                        }
                    });
                });
            });

        // 2. Bottom Status Bar + Selected Item 16-Segment Strip
        egui::TopBottomPanel::bottom("nova_statusbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                if let Some(sel) = self.selected_item().cloned() {
                    let lang = self.settings.language;
                    ui.horizontal(|ui| {
                        let arrow = if self.show_part_info { "v" } else { "^" };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{} {}  •  {} ({}x)",
                                        arrow,
                                        tr(lang, "Parça Bilgisi", "Part Info"),
                                        truncate_str(&sel.file_name, 42),
                                        sel.segments.len().max(1),
                                    ))
                                    .size(12.0)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            self.show_part_info = !self.show_part_info;
                        }
                        if let Some(err) = &sel.error_message {
                            ui.label(
                                RichText::new(format!("• {}: {}", tr(lang, "Hata", "Error"), truncate_str(err, 48)))
                                    .size(11.0)
                                    .color(theme::DANGER),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(tr(lang, "Detay", "Details")).size(11.5).color(theme::TEXT_PRIMARY))
                                        .fill(theme::BG_CARD_ELEVATED)
                                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                                        .corner_radius(CornerRadius::same(7)),
                                )
                                .clicked()
                            {
                                if let Some(ref id) = self.selected_id {
                                    let _ = nova_ipc::launch_detail_detached(id, false);
                                }
                            }
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(tr(lang, "Klasörü Aç", "Open Folder")).size(11.5).color(theme::TEXT_PRIMARY))
                                        .fill(theme::BG_CARD_ELEVATED)
                                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                                        .corner_radius(CornerRadius::same(7)),
                                )
                                .clicked()
                            {
                                open::that(&sel.destination_dir);
                            }
                            if sel.status == DownloadStatus::Completed {
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new(tr(lang, "▶ Dosyayı Aç", "▶ Open File")).size(11.5).color(theme::SUCCESS))
                                            .fill(theme::BG_CARD_ELEVATED)
                                            .stroke(Stroke::new(1.0f32, theme::SUCCESS))
                                            .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    open::that(sel.full_path());
                                }
                            } else if matches!(sel.status, DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled) {
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new(tr(lang, "▶ Devam Et", "▶ Resume")).size(11.5).color(theme::SUCCESS))
                                            .fill(theme::BG_CARD_ELEVATED)
                                            .stroke(Stroke::new(1.0f32, theme::BORDER))
                                            .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: sel.id.clone() }));
                                }
                            } else {
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new(tr(lang, "⏸ Duraklat", "⏸ Pause")).size(11.5).color(theme::WARNING))
                                            .fill(theme::BG_CARD_ELEVATED)
                                            .stroke(Stroke::new(1.0f32, theme::BORDER))
                                            .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Pause { id: sel.id.clone() }));
                                }
                            }
                        });
                    });
                    if !sel.segments.is_empty() {
                        ui.add_space(4.0);
                        widgets::draw_mini_segments(ui, &sel.segments);
                        if self.show_part_info {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(theme::BG_INPUT)
                                .stroke(Stroke::new(1.0f32, theme::BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("part_info_mini_scroll")
                                        .max_height(88.0)
                                        .show(ui, |ui| {
                                            egui::Grid::new("part_info_mini_grid")
                                                .num_columns(6)
                                                .spacing([20.0, 5.0])
                                                .show(ui, |ui| {
                                                    ui.label(RichText::new("#").size(11.0).color(theme::TEXT_MUTED));
                                                    ui.label(RichText::new(tr(lang, "Durum", "Status")).size(11.0).color(theme::TEXT_MUTED));
                                                    ui.label(RichText::new(tr(lang, "İndirilen", "Downloaded")).size(11.0).color(theme::TEXT_MUTED));
                                                    ui.label(RichText::new(tr(lang, "Toplam", "Total")).size(11.0).color(theme::TEXT_MUTED));
                                                    ui.label(RichText::new(tr(lang, "Hız", "Speed")).size(11.0).color(theme::TEXT_MUTED));
                                                    ui.label(RichText::new(tr(lang, "İlerleme", "Progress")).size(11.0).color(theme::TEXT_MUTED));
                                                    ui.end_row();

                                                    for seg in &sel.segments {
                                                        let (st_txt, st_col) = match seg.state {
                                                            SegmentState::Completed => (tr(lang, "Tamamlandı", "Completed"), theme::SUCCESS),
                                                            SegmentState::Active => (tr(lang, "Veri Alınıyor", "Receiving Data"), theme::ACCENT_CYAN),
                                                            SegmentState::Failed => (tr(lang, "Hata", "Failed"), theme::DANGER),
                                                            SegmentState::Pending => (tr(lang, "Bekliyor", "Pending"), theme::TEXT_MUTED),
                                                        };
                                                        let seg_total = seg.end.saturating_sub(seg.start).saturating_add(1);
                                                        ui.label(RichText::new(format!("{}", seg.index + 1)).size(11.0).color(theme::TEXT_SECONDARY));
                                                        ui.label(RichText::new(st_txt).size(11.0).color(st_col));
                                                        ui.label(RichText::new(format_bytes(seg.downloaded)).size(11.0).color(theme::TEXT_PRIMARY));
                                                        ui.label(RichText::new(format_bytes(seg_total)).size(11.0).color(theme::TEXT_SECONDARY));
                                                        ui.label(RichText::new(format_speed(seg.speed_bps)).size(11.0).color(theme::TEXT_SECONDARY));
                                                        let bar_col = match seg.state {
                                                            SegmentState::Completed => Some(theme::SUCCESS),
                                                            SegmentState::Active => Some(theme::SUCCESS),
                                                            SegmentState::Failed => Some(theme::DANGER),
                                                            SegmentState::Pending => Some(theme::TEXT_MUTED),
                                                        };
                                                        ui.scope(|ui| {
                                                            ui.set_width(140.0);
                                                            widgets::draw_progress_bar(ui, seg.progress(), 6.0, bar_col);
                                                        });
                                                        ui.end_row();
                                                    }
                                                });
                                        });
                                });
                        }
                    }
                    ui.add_space(6.0);
                }

                let active_count = self.items.iter().filter(|i| i.status.is_active()).count();
                let queued_count = self.items.iter().filter(|i| i.status == DownloadStatus::Queued).count();
                let done_count = self.items.iter().filter(|i| i.status == DownloadStatus::Completed).count();
                let total_bytes: u64 = self.items.iter().map(|i| i.downloaded_bytes).sum();

                ui.horizontal(|ui| {
                    let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    let dot_col = if self.agent_connected { theme::SUCCESS } else { theme::DANGER };
                    ui.painter().circle_filled(dot_r.center(), 4.0, dot_col);
                    ui.label(
                        RichText::new(if self.agent_connected { tr(self.settings.language, "Ajan Bağlı", "Agent Connected") } else { tr(self.settings.language, "Ajan Bağlanıyor...", "Connecting Agent...") })
                            .size(11.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.label(RichText::new("|").color(theme::BORDER));
                    ui.label(RichText::new(format!("{}: {active_count}", tr(self.settings.language, "Aktif", "Active"))).size(11.5).color(theme::TEXT_PRIMARY));
                    if queued_count > 0 {
                        ui.label(RichText::new("|").color(theme::BORDER));
                        ui.label(RichText::new(format!("{}: {queued_count}", tr(self.settings.language, "Bekleyen", "Queued"))).size(11.5).color(theme::WARNING));
                    }
                    ui.label(RichText::new("|").color(theme::BORDER));
                    ui.label(RichText::new(format!("{}: {done_count}", tr(self.settings.language, "Tamamlanan", "Completed"))).size(11.5).color(theme::SUCCESS));
                    ui.label(RichText::new("|").color(theme::BORDER));
                    ui.label(
                        RichText::new(format!("{}: {}", tr(self.settings.language, "Anlık Hız", "Speed"), format_speed(self.total_speed)))
                            .size(11.5)
                            .strong()
                            .color(theme::ACCENT_CYAN),
                    );
                    ui.label(RichText::new("|").color(theme::BORDER));
                    ui.label(
                        RichText::new(format!("{}: {}", tr(self.settings.language, "Toplam", "Total"), format_bytes(total_bytes)))
                            .size(11.5)
                            .color(theme::TEXT_SECONDARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.settings.post_download_action == PostDownloadAction::Shutdown {
                            if ui
                                .small_button(tr(self.settings.language, "Kapatmayı İptal", "Cancel Shutdown"))
                                .clicked()
                            {
                                #[cfg(windows)]
                                {
                                    let _ = std::process::Command::new("shutdown").arg("/a").spawn();
                                }
                                self.settings.post_download_action = PostDownloadAction::None;
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::UpdateSettings {
                                    settings: self.settings.clone(),
                                }));
                            }
                            ui.add_space(4.0);
                        }
                        ui.scope(|ui| {
                            ui.set_width(140.0);
                            let samples: Vec<f64> = self.speed_history.iter().copied().collect();
                            widgets::draw_sparkline(ui, &samples, 20.0);
                        });
                        ui.add_space(6.0);
                        let limit_label = match self.settings.speed_limit_kbps {
                            0 => tr(self.settings.language, "Hız: Limitsiz", "Speed: Unlimited"),
                            5120 => tr(self.settings.language, "Hız: 5 MB/s", "Speed: 5 MB/s"),
                            10240 => tr(self.settings.language, "Hız: 10 MB/s", "Speed: 10 MB/s"),
                            25600 => tr(self.settings.language, "Hız: 25 MB/s", "Speed: 25 MB/s"),
                            _ => tr(self.settings.language, "Hız: Sınırlı", "Speed: Limited"),
                        };
                        if ui
                            .small_button(limit_label)
                            .on_hover_text(tr(self.settings.language, "Hız limitini değiştir (Limitsiz → 5 → 10 → 25 MB/s)", "Cycle speed limit (Unlimited → 5 → 10 → 25 MB/s)"))
                            .clicked()
                        {
                            self.settings.speed_limit_kbps = match self.settings.speed_limit_kbps {
                                0 => 5120,
                                5120 => 10240,
                                10240 => 25600,
                                _ => 0,
                            };
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::UpdateSettings {
                                settings: self.settings.clone(),
                            }));
                        }
                    });
                });
            });

        // 3. Left Category Tree
        egui::SidePanel::left("nova_categories")
            .resizable(false)
            .exact_width(210.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                let count_all = self.items.len();
                let count_archives = self.items.iter().filter(|i| i.category() == FileCategory::Archives).count();
                let count_docs = self.items.iter().filter(|i| i.category() == FileCategory::Documents).count();
                let count_programs = self.items.iter().filter(|i| i.category() == FileCategory::Programs).count();
                let count_videos = self.items.iter().filter(|i| i.category() == FileCategory::Videos).count();
                let count_active = self.items.iter().filter(|i| i.status.is_active() || i.status == DownloadStatus::Queued).count();
                let count_done = self.items.iter().filter(|i| i.status == DownloadStatus::Completed).count();
                let count_paused = self.items.iter().filter(|i| i.status == DownloadStatus::Paused).count();
                let count_failed = self.items.iter().filter(|i| matches!(i.status, DownloadStatus::Failed | DownloadStatus::Cancelled)).count();

                let lang = self.settings.language;
                sidebar_section_label(ui, tr(lang, "KATEGORİLER", "CATEGORIES"));
                nav_item(ui, &mut self.filter, NavFilter::All, NavIcon::All, tr(lang, "Tüm İndirmeler", "All Downloads"), Some(count_all));
                nav_item(ui, &mut self.filter, NavFilter::CatArchives, NavIcon::Archive, tr(lang, "Sıkıştırılmış", "Archives"), Some(count_archives));
                nav_item(ui, &mut self.filter, NavFilter::CatDocuments, NavIcon::Document, tr(lang, "Belgeler", "Documents"), Some(count_docs));
                nav_item(ui, &mut self.filter, NavFilter::CatPrograms, NavIcon::Program, tr(lang, "Programlar", "Programs"), Some(count_programs));
                nav_item(ui, &mut self.filter, NavFilter::CatVideos, NavIcon::Video, tr(lang, "Videolar", "Videos"), Some(count_videos));

                ui.add_space(14.0);
                sidebar_section_label(ui, tr(lang, "DURUM", "STATUS"));
                nav_item(ui, &mut self.filter, NavFilter::Active, NavIcon::Active, tr(lang, "Tamamlanmamış", "In Progress"), Some(count_active));
                nav_item(ui, &mut self.filter, NavFilter::Completed, NavIcon::Completed, tr(lang, "Tamamlanan", "Completed"), Some(count_done));
                nav_item(ui, &mut self.filter, NavFilter::Paused, NavIcon::Paused, tr(lang, "Duraklatılan", "Paused"), Some(count_paused));
                nav_item(ui, &mut self.filter, NavFilter::Failed, NavIcon::Failed, tr(lang, "Hatalı / İptal", "Failed / Cancelled"), Some(count_failed));

                let total_dl: u64 = self.items.iter().map(|i| i.downloaded_bytes).sum();
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    egui::Frame::new()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0f32, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new(format!("{} • {}", tr(lang, "Toplam Veri", "Total Data"), format_bytes(total_dl)))
                                    .size(11.0)
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.horizontal(|ui| {
                                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                ui.painter().circle_filled(
                                    dot_r.center(),
                                    3.5,
                                    if self.agent_connected { theme::SUCCESS } else { theme::DANGER },
                                );
                                ui.label(
                                    RichText::new(concat!("NOVA v", env!("CARGO_PKG_VERSION"), " • Turbo"))
                                        .size(11.5)
                                        .strong()
                                        .color(theme::ACCENT_CYAN),
                                );
                            });
                        });
                });
            });

        // 4. Main IDM Table + Live Telemetry Strip
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_CANVAS)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                if let Some((msg, is_err, _)) = self.toast.clone() {
                    let col = if is_err { theme::DANGER } else { theme::SUCCESS };
                    let mut dismiss_toast = false;
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 28))
                        .stroke(Stroke::new(1.0f32, col))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&msg).color(col).strong().size(12.0));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("✕").clicked() {
                                        dismiss_toast = true;
                                    }
                                });
                            });
                        });
                    if dismiss_toast {
                        self.toast = None;
                    }
                    ui.add_space(8.0);
                }

                if self.show_kpi_cards {
                    self.render_telemetry_strip(ui);
                    ui.add_space(6.0);
                } else {
                    self.render_compact_telemetry_bar(ui);
                    ui.add_space(6.0);
                }

                let filtered: Vec<DownloadItem> = self.filtered_items().into_iter().cloned().collect();
                if !self.items.is_empty() {
                    self.render_list_action_bar(ui, filtered.len());
                    ui.add_space(6.0);
                }
                self.render_idm_table(ui, &filtered);
            });

        self.render_modals(ctx);

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("nova_drop_overlay"),
            ));
            painter.rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 18, 195),
            );
            let box_rect = screen.shrink(32.0);
            painter.rect_stroke(
                box_rect,
                CornerRadius::same(16),
                Stroke::new(2.5f32, theme::ACCENT_CYAN),
                StrokeKind::Inside,
            );
            painter.text(
                box_rect.center(),
                egui::Align2::CENTER_CENTER,
                tr(
                    self.settings.language,
                    "⬇  URL Listesi (.txt) veya Bağlantı Dosyasını Buraya Bırakın",
                    "⬇  Drop URL List (.txt) or Link File Here",
                ),
                egui::FontId::proportional(18.0),
                theme::ACCENT_CYAN,
            );
        }
    }
}

impl NovaApp {
    fn render_list_action_bar(&mut self, ui: &mut egui::Ui, visible_count: usize) {
        let filter_title = match self.filter {
            NavFilter::All => tr(self.settings.language, "Tüm İndirmeler", "All Downloads"),
            NavFilter::Active => tr(self.settings.language, "Tamamlanmamış İndirmeler", "In Progress"),
            NavFilter::Completed => tr(self.settings.language, "Tamamlanan İndirmeler", "Completed"),
            NavFilter::Paused => tr(self.settings.language, "Duraklatılan İndirmeler", "Paused"),
            NavFilter::Failed => tr(self.settings.language, "Hatalı / İptal Edilenler", "Failed / Cancelled"),
            NavFilter::CatArchives => tr(self.settings.language, "Sıkıştırılmış Dosyalar", "Archives"),
            NavFilter::CatPrograms => tr(self.settings.language, "Programlar", "Programs"),
            NavFilter::CatVideos => tr(self.settings.language, "Videolar", "Videos"),
            NavFilter::CatDocuments => tr(self.settings.language, "Belgeler", "Documents"),
        };

        egui::Frame::new()
            .fill(theme::BG_SIDEBAR)
            .stroke(Stroke::new(1.0f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{filter_title} ({visible_count})"))
                            .size(12.5)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.show_kpi_cards
                    && ui
                        .small_button(tr(self.settings.language, "📊 Özeti Gizle", "📊 Hide Summary"))
                        .clicked()
                {
                    self.show_kpi_cards = false;
                }
                        if self.confirm_delete_all {
                            if ui.small_button(tr(self.settings.language, "Vazgeç", "Cancel")).clicked() {
                                self.confirm_delete_all = false;
                            }
                            if widgets::danger_button(ui, tr(self.settings.language, "Evet, Tümünü Sil", "Yes, Delete All")).clicked() {
                                self.items.clear();
                                self.selected_id = None;
                                self.confirm_delete_all = false;
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::RemoveAll {
                                    delete_file: false,
                                }));
                            }
                        } else {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tr(self.settings.language, "Tümünü Sil", "Delete All"))
                                            .size(11.5)
                                            .color(theme::DANGER),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(239, 68, 68, 22))
                                    .stroke(Stroke::new(1.0f32, Color32::from_rgba_unmultiplied(239, 68, 68, 120)))
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .on_hover_text(tr(self.settings.language, "Listedeki tüm indirme kayıtlarını temizle", "Clear all downloads from list"))
                                .clicked()
                            {
                                self.confirm_delete_all = true;
                            }
                        }

                        let failed_ids: Vec<String> = self
                            .items
                            .iter()
                            .filter(|i| i.status == DownloadStatus::Failed)
                            .map(|i| i.id.clone())
                            .collect();
                        if !failed_ids.is_empty()
                            && ui
                                .small_button(format!(
                                    "↻ {} ({})",
                                    tr(self.settings.language, "Hatalıları Yeniden Dene", "Retry Failed"),
                                    failed_ids.len()
                                ))
                                .on_hover_text(tr(self.settings.language, "Hatalı tüm indirmeleri yeniden başlat", "Retry all failed downloads"))
                                .clicked()
                        {
                            for fid in failed_ids {
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: fid }));
                            }
                        }
                        if ui
                            .small_button(tr(self.settings.language, "Tamamlananları Temizle", "Clear Completed"))
                            .on_hover_text(tr(self.settings.language, "Biten ve iptal edilen kayıtları kaldır", "Remove completed and cancelled items"))
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::ClearCompleted));
                        }
                        if ui
                            .small_button(tr(self.settings.language, "Tümünü Duraklat", "Pause All"))
                            .on_hover_text(tr(self.settings.language, "Aktif ve sıradaki tüm indirmeleri duraklat", "Pause all active and queued downloads"))
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::PauseAll));
                        }
                        if ui
                            .small_button(tr(self.settings.language, "Tümünü Başlat", "Start All"))
                            .on_hover_text(tr(self.settings.language, "Duraklatılan tüm indirmeleri başlat", "Resume all paused downloads"))
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::ResumeAll));
                        }
                    });
                });
            });
    }

    fn render_compact_telemetry_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.settings.language;
        let active_count = self.items.iter().filter(|i| i.status.is_active()).count();
        let queued_count = self.items.iter().filter(|i| i.status == DownloadStatus::Queued).count();
        let done_count = self.items.iter().filter(|i| i.status == DownloadStatus::Completed).count();
        let limit_label = if self.settings.speed_limit_kbps == 0 {
            tr(lang, "Limitsiz", "Unlimited").to_string()
        } else {
            format!("{} KB/s", self.settings.speed_limit_kbps)
        };

        egui::Frame::new()
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr(lang, "Hız:", "Speed:")).size(11.5).color(theme::TEXT_SECONDARY));
                    ui.label(RichText::new(format_speed(self.total_speed)).size(11.5).strong().color(theme::ACCENT_CYAN));
                    ui.label(RichText::new("•").color(theme::BORDER));
                    ui.label(RichText::new(format!("{}: {active_count} / {queued_count}", tr(lang, "Aktif/Sıra", "Active/Queue"))).size(11.5).color(theme::TEXT_PRIMARY));
                    ui.label(RichText::new("•").color(theme::BORDER));
                    let done_bytes: u64 = self.items.iter().filter(|i| i.status == DownloadStatus::Completed).map(|i| i.downloaded_bytes).sum();
                    ui.label(RichText::new(format!("{}: {done_count} ({})", tr(lang, "Tamamlanan", "Completed"), format_bytes(done_bytes))).size(11.5).color(theme::SUCCESS));
                    ui.label(RichText::new("•").color(theme::BORDER));
                    ui.label(RichText::new(format!("{}: {}x Turbo", tr(lang, "Motor", "Engine"), self.settings.default_connections)).size(11.5).color(theme::ACCENT_GLOW));
                    ui.label(RichText::new("•").color(theme::BORDER));
                    ui.label(RichText::new(format!("Limit: {limit_label}")).size(11.5).color(theme::TEXT_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(tr(lang, "📊 Özeti Göster", "📊 Show Summary")).clicked() {
                            self.show_kpi_cards = true;
                        }
                    });
                });
            });
    }

    fn render_telemetry_strip(&mut self, ui: &mut egui::Ui) {
        let lang = self.settings.language;
        let active_count = self.items.iter().filter(|i| i.status.is_active()).count();
        let queued_count = self.items.iter().filter(|i| i.status == DownloadStatus::Queued).count();
        let done_count = self.items.iter().filter(|i| i.status == DownloadStatus::Completed).count();
        let limit_label = if self.settings.speed_limit_kbps == 0 {
            tr(lang, "Limitsiz", "Unlimited").to_string()
        } else {
            format!("{} KB/s", self.settings.speed_limit_kbps)
        };

        ui.columns(4, |cols| {
            telemetry_pill(
                &mut cols[0],
                tr(lang, "ANLIK HIZ", "LIVE SPEED"),
                &format_speed(self.total_speed),
                &format!("{}x {}", self.settings.default_connections, tr(lang, "çoklu parça motor", "multi-part engine")),
                theme::ACCENT_CYAN,
            );
            telemetry_pill(
                &mut cols[1],
                tr(lang, "AKTİF / SIRADA", "ACTIVE / QUEUED"),
                &format!("{active_count} / {queued_count}"),
                &format!("{}: {}", tr(lang, "Eşzamanlı limit", "Concurrent limit"), self.settings.max_concurrent_downloads),
                theme::ACCENT_GLOW,
            );
            telemetry_pill(
                &mut cols[2],
                tr(lang, "TAMAMLANAN", "COMPLETED"),
                &done_count.to_string(),
                tr(lang, "İndirilenler klasörüne hazır", "Ready in Downloads folder"),
                theme::SUCCESS,
            );
            telemetry_pill(
                &mut cols[3],
                tr(lang, "HIZ LİMİTİ & YENİDEN", "SPEED LIMIT & RETRY"),
                &limit_label,
                &format!("{}: {}x", tr(lang, "Otomatik tekrar", "Auto retry"), self.settings.max_retries),
                theme::PURPLE,
            );
        });
    }

    fn render_idm_table(&mut self, ui: &mut egui::Ui, rows_in: &[DownloadItem]) {
        let mut sorted_rows: Vec<DownloadItem> = rows_in.to_vec();
        match self.sort_col {
            SortCol::Default => {}
            SortCol::Name => sorted_rows.sort_by(|a, b| {
                let ord = a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase());
                if self.sort_asc { ord } else { ord.reverse() }
            }),
            SortCol::Size => sorted_rows.sort_by(|a, b| {
                let ord = a.total_bytes.unwrap_or(0).cmp(&b.total_bytes.unwrap_or(0));
                if self.sort_asc { ord } else { ord.reverse() }
            }),
            SortCol::Status => sorted_rows.sort_by(|a, b| {
                let ord = a.status.label(self.settings.language).cmp(b.status.label(self.settings.language));
                if self.sort_asc { ord } else { ord.reverse() }
            }),
            SortCol::Speed => sorted_rows.sort_by(|a, b| {
                let ord = a.speed_bps.partial_cmp(&b.speed_bps).unwrap_or(std::cmp::Ordering::Equal);
                if self.sort_asc { ord } else { ord.reverse() }
            }),
            SortCol::Eta => sorted_rows.sort_by(|a, b| {
                let ord = a.eta_seconds.unwrap_or(u64::MAX).cmp(&b.eta_seconds.unwrap_or(u64::MAX));
                if self.sort_asc { ord } else { ord.reverse() }
            }),
        }
        let rows = &sorted_rows;

        let total_w = ui.available_width().max(680.0);
        let w_size = (total_w * 0.095).clamp(84.0, 120.0);
        let w_status = (total_w * 0.21).clamp(185.0, 260.0);
        let w_speed = (total_w * 0.105).clamp(90.0, 130.0);
        let w_eta = (total_w * 0.085).clamp(76.0, 110.0);
        let w_conns = (total_w * 0.06).clamp(56.0, 78.0);
        let w_actions = 136.0;
        let w_name = (total_w - w_size - w_status - w_speed - w_eta - w_conns - w_actions).max(180.0);

        let header_h = 36.0;
        let (h_rect, h_resp) = ui.allocate_exact_size(Vec2::new(total_w, header_h), Sense::click());
        let p = ui.painter();
        p.rect_filled(h_rect, CornerRadius::same(7), theme::BG_CARD_ELEVATED);
        p.rect_stroke(h_rect, CornerRadius::same(7), Stroke::new(1.0f32, theme::BORDER), StrokeKind::Inside);

        let lang = self.settings.language;
        let cols = [
            (tr(lang, "Dosya Adı", "File Name"), w_name, Some(SortCol::Name)),
            (tr(lang, "Boyut", "Size"), w_size, Some(SortCol::Size)),
            (tr(lang, "Durum & İlerleme", "Status & Progress"), w_status, Some(SortCol::Status)),
            (tr(lang, "Aktarım Hızı", "Speed"), w_speed, Some(SortCol::Speed)),
            (tr(lang, "Kalan Süre", "ETA"), w_eta, Some(SortCol::Eta)),
            (tr(lang, "Parça", "Segs"), w_conns, None),
            (tr(lang, "İşlemler", "Actions"), w_actions, None),
        ];

        let mut x = h_rect.min.x + 12.0;
        for (idx, (title, cw, sort_opt)) in cols.iter().enumerate() {
            if idx > 0 {
                p.line_segment(
                    [Pos2::new(x - 6.0, h_rect.min.y + 8.0), Pos2::new(x - 6.0, h_rect.max.y - 8.0)],
                    Stroke::new(1.0f32, theme::BORDER_SUBTLE),
                );
            }
            let label = match sort_opt {
                Some(sc) if *sc == self.sort_col => {
                    if self.sort_asc { format!("{title} ▲") } else { format!("{title} ▼") }
                }
                Some(_) => format!("{title} ↕"),
                None => (*title).to_string(),
            };
            p.text(
                Pos2::new(x, h_rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(11.5),
                if sort_opt.is_some_and(|sc| sc == self.sort_col) { theme::ACCENT_CYAN } else { theme::TEXT_SECONDARY },
            );
            if h_resp.clicked() {
                if let (Some(sc), Some(pos)) = (sort_opt, h_resp.interact_pointer_pos()) {
                    if pos.x >= x - 6.0 && pos.x < x + cw - 6.0 {
                        if self.sort_col == *sc {
                            self.sort_asc = !self.sort_asc;
                        } else {
                            self.sort_col = *sc;
                            self.sort_asc = true;
                        }
                    }
                }
            }
            x += cw;
        }

        ui.add_space(4.0);

        if rows.is_empty() {
            let avail_h = ui.available_height().max(260.0);
            egui::Frame::new()
                .fill(theme::BG_CARD)
                .stroke(Stroke::new(1.0f32, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(24))
                .show(ui, |ui| {
                    ui.set_min_height((avail_h - 8.0).max(240.0));
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.add_space(((avail_h - 210.0) * 0.4).max(20.0));
                        widgets::draw_nova_logo_tex(ui, self.logo_texture.as_ref(), 64.0);
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(if matches!(lang, AppLang::Tr) { concat!("NOVA v", env!("CARGO_PKG_VERSION"), " Turbo Hazır") } else { concat!("NOVA v", env!("CARGO_PKG_VERSION"), " Turbo Ready") })
                                .size(19.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "{}x {} • {}",
                                self.settings.default_connections,
                                tr(lang, "parçalı hızlandırma aktif", "segment acceleration active"),
                                tr(lang, "URL ekleyin veya .txt listesi sürükleyip bırakın", "Add a URL or drag & drop a .txt list")
                            ))
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            let btn_w = 148.0;
                            let btn_h = 36.0;
                            let btn_row_w = btn_w * 3.0 + 20.0;
                            let pad = ((ui.available_width() - btn_row_w) / 2.0).max(0.0);
                            ui.add_space(pad);
                            if widgets::gradient_outline_button(ui, tr(lang, "+ Yeni İndirme", "+ New Download"), Vec2::new(btn_w, btn_h)).clicked() {
                                self.modal = ActiveModal::AddUrl;
                            }
                            ui.add_space(10.0);
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(tr(lang, "Link Collector", "Link Collector")).size(12.5).strong().color(theme::TEXT_PRIMARY))
                                        .min_size(Vec2::new(btn_w, btn_h))
                                        .fill(theme::BG_CARD_ELEVATED)
                                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                                        .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                self.modal = ActiveModal::LinkCollector;
                            }
                            ui.add_space(10.0);
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(tr(lang, "Tarayıcı Eklentisi", "Browser Extension")).size(12.5).strong().color(theme::TEXT_PRIMARY))
                                        .min_size(Vec2::new(btn_w, btn_h))
                                        .fill(theme::BG_CARD_ELEVATED)
                                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                                        .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                self.modal = ActiveModal::Extensions;
                            }
                        });
                    });
                });
            return;
        }

        let row_h = 62.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for idx in range {
                    let item = &rows[idx];
                    let is_sel = self.selected_id.as_deref() == Some(item.id.as_str());
                    let (outer_rect, resp) = ui.allocate_exact_size(
                        Vec2::new(total_w, row_h),
                        Sense::click(),
                    );
                    let r_rect = outer_rect.shrink2(Vec2::new(0.0, 3.5));
                    let hover_t = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());

                    let bg = if is_sel {
                        Color32::from_rgb(38, 38, 52)
                    } else if hover_t > 0.05 {
                        Color32::from_rgb(
                            (28.0 + hover_t * 10.0) as u8,
                            (28.0 + hover_t * 10.0) as u8,
                            (36.0 + hover_t * 12.0) as u8,
                        )
                    } else {
                        theme::BG_CARD
                    };
                    let border_col = if is_sel {
                        theme::ACCENT_BLUE
                    } else if item.status == DownloadStatus::Downloading {
                        Color32::from_rgba_unmultiplied(86, 204, 242, 95)
                    } else {
                        theme::BORDER_SUBTLE
                    };

                    let rp = ui.painter();
                    rp.rect_filled(r_rect, CornerRadius::same(9), bg);
                    rp.rect_stroke(r_rect, CornerRadius::same(9), Stroke::new(1.0f32, border_col), StrokeKind::Inside);
                    if is_sel {
                        let accent_bar = Rect::from_min_size(
                            Pos2::new(r_rect.min.x + 1.0, r_rect.min.y + 6.0),
                            Vec2::new(3.5, r_rect.height() - 12.0),
                        );
                        rp.rect_filled(accent_bar, CornerRadius::same(2), theme::ACCENT_CYAN);
                    }

                    let mut cx = r_rect.min.x + 14.0;
                    let cy = r_rect.center().y;

                    let cat = item.category();
                    let cat_col = match cat {
                        FileCategory::Archives => theme::PURPLE,
                        FileCategory::Programs => theme::ACCENT_BLUE,
                        FileCategory::Videos => theme::ACCENT_CYAN,
                        FileCategory::Audio => theme::ACCENT_GLOW,
                        FileCategory::Documents => theme::WARNING,
                        FileCategory::Other => theme::SUCCESS,
                    };
                    let ext_tag = item
                        .file_name
                        .rsplit('.')
                        .next()
                        .filter(|e| e.len() <= 4 && !e.is_empty())
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| cat.tag().to_string());
                    widgets::draw_file_type_badge(rp, Pos2::new(cx + 17.0, cy), &ext_tag, cat_col);

                    let display_name = truncate_str(&item.file_name, ((w_name - 64.0) / 7.2) as usize);
                    rp.text(
                        Pos2::new(cx + 44.0, cy - 8.5),
                        egui::Align2::LEFT_CENTER,
                        display_name,
                        egui::FontId::proportional(13.0),
                        theme::TEXT_PRIMARY,
                    );
                    let sub_line = if let Some(err) = &item.error_message {
                        format!("{} • {}", item.source_host, truncate_str(err, 42))
                    } else if let Some(done_at) = item.completed_at {
                        format!(
                            "{} • {} • {}",
                            item.source_host,
                            done_at.with_timezone(&chrono::Local).format("%H:%M"),
                            truncate_str(&item.destination_dir, 32)
                        )
                    } else {
                        format!("{} • {}", item.source_host, truncate_str(&item.destination_dir, 40))
                    };
                    rp.text(
                        Pos2::new(cx + 44.0, cy + 9.5),
                        egui::Align2::LEFT_CENTER,
                        sub_line,
                        egui::FontId::proportional(10.5),
                        if item.error_message.is_some() { theme::DANGER } else { theme::TEXT_MUTED },
                    );
                    cx += w_name;

                    let size_txt = match item.total_bytes {
                        Some(tot) if item.status != DownloadStatus::Completed && item.downloaded_bytes > 0 => {
                            format!("{}/{}", format_bytes(item.downloaded_bytes), format_bytes(tot))
                        }
                        Some(tot) => format_bytes(tot),
                        None if item.downloaded_bytes > 0 => format_bytes(item.downloaded_bytes),
                        None => "-".to_string(),
                    };
                    rp.text(
                        Pos2::new(cx, cy),
                        egui::Align2::LEFT_CENTER,
                        size_txt,
                        egui::FontId::proportional(11.5),
                        theme::TEXT_SECONDARY,
                    );
                    cx += w_size;

                    let prog = item.progress();
                    let status_col = match item.status {
                        DownloadStatus::Completed => theme::SUCCESS,
                        DownloadStatus::Downloading | DownloadStatus::Probing => theme::ACCENT_CYAN,
                        DownloadStatus::Paused | DownloadStatus::Queued => theme::WARNING,
                        DownloadStatus::Failed | DownloadStatus::Cancelled => theme::DANGER,
                    };
                    let bar_rect = Rect::from_min_size(
                        Pos2::new(cx, cy + 6.0),
                        Vec2::new(w_status - 22.0, 5.5),
                    );
                    let bar_override = match item.status {
                        DownloadStatus::Downloading | DownloadStatus::Probing => None,
                        _ => Some(status_col),
                    };
                    widgets::draw_gradient_progress_bar_in_rect(&rp, bar_rect, prog, bar_override);
                    let status_prefix = if item.status == DownloadStatus::Failed { "⚠ " } else { "" };
                    let status_label = format!("{}{} ({:.0}%)", status_prefix, item.status.label(lang), prog * 100.0);
                    rp.text(
                        Pos2::new(cx, cy - 7.0),
                        egui::Align2::LEFT_CENTER,
                        status_label,
                        egui::FontId::proportional(11.0),
                        status_col,
                    );
                    cx += w_status;

                    rp.text(
                        Pos2::new(cx, cy),
                        egui::Align2::LEFT_CENTER,
                        format_speed(item.speed_bps),
                        egui::FontId::proportional(11.5),
                        if item.status == DownloadStatus::Downloading {
                            theme::ACCENT_GLOW
                        } else {
                            theme::TEXT_MUTED
                        },
                    );
                    cx += w_speed;

                    rp.text(
                        Pos2::new(cx, cy),
                        egui::Align2::LEFT_CENTER,
                        format_eta_lang(item.eta_seconds, lang),
                        egui::FontId::proportional(11.5),
                        theme::TEXT_SECONDARY,
                    );
                    cx += w_eta;

                    rp.text(
                        Pos2::new(cx, cy),
                        egui::Align2::LEFT_CENTER,
                        format!("{}x", item.connections),
                        egui::FontId::proportional(11.5),
                        if !item.supports_ranges && item.total_bytes.is_some() {
                            theme::WARNING
                        } else {
                            theme::TEXT_SECONDARY
                        },
                    );
                    cx += w_conns;

                    let act_rect = Rect::from_center_size(
                        Pos2::new(cx + (w_actions - 16.0) * 0.5, cy),
                        Vec2::new(w_actions - 8.0, 30.0),
                    );
                    let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    act_ui.spacing_mut().item_spacing.x = 5.0;
                    let is_paused_or_err = matches!(
                        item.status,
                        DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                    );
                    if item.status == DownloadStatus::Completed {
                        if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Resume, theme::SUCCESS, 28.0, true)
                            .on_hover_text(tr(lang, "Dosyayı Aç", "Open File"))
                            .clicked()
                        {
                            open::that(item.full_path());
                        }
                    }
                    if resp.secondary_clicked() {
                        self.selected_id = Some(item.id.clone());
                    }
                    resp.context_menu(|ui| {
                        if ui.button(tr(lang, "Klasörü Aç", "Open Folder")).clicked() {
                            let _ = open::that(&item.destination_dir);
                            ui.close_menu();
                        }
                        if ui.button(tr(lang, "URL'yi Kopyala", "Copy URL")).clicked() {
                            ui.ctx().copy_text(item.url.clone());
                            self.toast = Some((tr(lang, "İndirme bağlantısı kopyalandı.", "Download URL copied.").into(), false, Instant::now()));
                            ui.close_menu();
                        }
                        if ui.button(tr(lang, "SHA-256 Doğrula", "Verify SHA-256")).clicked() {
                            self.hash_target_id = item.id.clone();
                            self.hash_target_name = item.file_name.clone();
                            self.hash_computed = None;
                            self.modal = ActiveModal::HashCheck;
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::ComputeHash { id: item.id.clone() }));
                            ui.close_menu();
                        }
                        if ui.button(tr(lang, "Kaydı Kaldır", "Remove Record")).clicked() {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Remove {
                                id: item.id.clone(),
                                delete_file: false,
                            }));
                            ui.close_menu();
                        }
                    });
                    if is_paused_or_err {
                        if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Resume, theme::SUCCESS, 28.0, true)
                            .on_hover_text(tr(lang, "Devam Et", "Resume"))
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: item.id.clone() }));
                        }
                    } else {
                        if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Pause, theme::WARNING, 28.0, true)
                            .on_hover_text(tr(lang, "Duraklat", "Pause"))
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Pause { id: item.id.clone() }));
                        }
                    }
                    if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Settings, theme::PURPLE, 28.0, true)
                        .on_hover_text(tr(lang, "Detayları Aç", "Open Details"))
                        .clicked()
                    {
                        self.selected_id = Some(item.id.clone());
                        let _ = nova_ipc::launch_detail_detached(&item.id, false);
                    }
                    if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Batch, theme::ACCENT_CYAN, 28.0, true)
                        .on_hover_text(tr(lang, "Klasörü Aç", "Open Folder"))
                        .clicked()
                    {
                        open::that(&item.destination_dir);
                    }
                    if widgets::icon_tile_button(&mut act_ui, ToolbarIcon::Delete, theme::DANGER, 28.0, true)
                        .on_hover_text(tr(lang, "Sil (Shift+Tık: Diskten de sil)", "Remove (Shift+Click: Delete from disk)"))
                        .clicked()
                    {
                        let shift_held = ui.input(|i| i.modifiers.shift);
                        let rem_id = item.id.clone();
                        self.items.retain(|it| it.id != rem_id);
                        if self.selected_id.as_deref() == Some(rem_id.as_str()) {
                            self.selected_id = None;
                        }
                        let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Remove {
                            id: rem_id,
                            delete_file: shift_held,
                        }));
                    }

                    if let Some(ref err_msg) = item.error_message {
                        resp.clone().on_hover_text(err_msg);
                    }
                    if resp.clicked() || resp.secondary_clicked() {
                        self.selected_id = Some(item.id.clone());
                    }
                    if resp.double_clicked() {
                        if item.status == DownloadStatus::Completed {
                            open::that(item.full_path());
                        } else {
                            self.selected_id = Some(item.id.clone());
                            if let Some(ref id) = self.selected_id {
                                    let _ = nova_ipc::launch_detail_detached(id, false);
                                }
                        }
                    }

                    resp.context_menu(|ui| {
                        if matches!(
                            item.status,
                            DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                        ) {
                            if ui.button(tr(lang, "İndirmeyi Başlat / Devam Et", "Start / Resume")).clicked() {
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: item.id.clone() }));
                                ui.close_menu();
                            }
                        } else if item.status != DownloadStatus::Completed {
                            if ui.button(tr(lang, "Duraklat", "Pause")).clicked() {
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Pause { id: item.id.clone() }));
                                ui.close_menu();
                            }
                        }

                        if ui.button(format!("{}-{}", item.segments.len().max(1), tr(lang, "Parça Bağlantı Detayı", "Segment Details"))).clicked() {
                            self.selected_id = Some(item.id.clone());
                            if let Some(ref id) = self.selected_id {
                                    let _ = nova_ipc::launch_detail_detached(id, false);
                                }
                            ui.close_menu();
                        }
                        if item.status == DownloadStatus::Completed && ui.button(tr(lang, "Dosyayı Aç", "Open File")).clicked() {
                            open::that(item.full_path());
                            ui.close_menu();
                        }
                        if ui.button(tr(self.settings.language, "Bağlantıyı Kopyala", "Copy URL")).clicked() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(item.url.clone());
                            }
                            self.toast = Some((
                                tr(self.settings.language, "URL panoya kopyalandı.", "URL copied to clipboard.").to_string(),
                                false,
                                Instant::now(),
                            ));
                            ui.close_menu();
                        }
                        if ui.button(tr(self.settings.language, "Klasörü Aç", "Open Folder")).clicked() {
                            open::that(&item.destination_dir);
                            ui.close_menu();
                        }
                        if let Some(ref err_msg) = item.error_message {
                            if ui.button(tr(lang, "Hata Mesajını Kopyala", "Copy Error Message")).clicked() {
                                ui.ctx().copy_text(err_msg.clone());
                                self.toast = Some((
                                    tr(lang, "Hata mesajı panoya kopyalandı.", "Error message copied to clipboard.").into(),
                                    false,
                                    Instant::now(),
                                ));
                                ui.close_menu();
                            }
                        }

                        if ui.button(tr(lang, "İndirme Adresini Yenile...", "Refresh Download URL...")).clicked() {
                            self.refresh_id = item.id.clone();
                            self.refresh_url_input = item.url.clone();
                            self.modal = ActiveModal::RefreshUrl;
                            ui.close_menu();
                        }
                        if item.status == DownloadStatus::Completed && ui.button(tr(lang, "SHA-256 Bütünlük Doğrula...", "Verify SHA-256...")).clicked() {
                            self.hash_target_id = item.id.clone();
                            self.hash_target_name = item.file_name.clone();
                            self.hash_computed = None;
                            self.hash_expected.clear();
                            self.hash_busy = true;
                            self.modal = ActiveModal::HashCheck;
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::ComputeHash { id: item.id.clone() }));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(tr(lang, "Listeden Sil", "Remove from List")).clicked() {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Remove {
                                id: item.id.clone(),
                                delete_file: false,
                            }));
                            ui.close_menu();
                        }
                        if ui.button(tr(lang, "Diskten ve Listeden Sil", "Delete with File")).clicked() {
                            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Remove {
                                id: item.id.clone(),
                                delete_file: true,
                            }));
                            ui.close_menu();
                        }
                    });
                }
            });
    }

    fn render_modals(&mut self, ctx: &egui::Context) {
        match self.modal {
            ActiveModal::None => {}
            ActiveModal::AddUrl => {
                let mut open = true;
                let lang = self.settings.language;
                egui::Window::new(tr(lang, "İndirme Ekle", "Add download"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(560.0)
                    .max_width(560.0)
                    .show(ctx, |ui| {
                        // Row 1: URL + Paste / Copy
                        let mut url_submitted = false;
                        ui.horizontal(|ui| {
                            let url_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.add_url)
                                    .hint_text("https://...")
                                    .desired_width(440.0),
                            );
                            if url_resp.changed() && self.add_name.trim().is_empty() && !self.add_url.trim().is_empty() {
                                let inferred = nova_core::infer_filename_from_url(self.add_url.trim());
                                if inferred != "download.bin" {
                                    self.add_name = inferred;
                                }
                            }
                            url_submitted = url_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if ui.button(tr(lang, "Yapıştır", "Paste")).on_hover_text(tr(lang, "Panodan yapıştır", "Paste from clipboard")).clicked() {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    if let Ok(txt) = cb.get_text() {
                                        let trimmed = txt.trim().to_string();
                                        if !trimmed.is_empty() {
                                            self.add_url = trimmed;
                                            if self.add_name.trim().is_empty() {
                                                let inferred = nova_core::infer_filename_from_url(&self.add_url);
                                                if inferred != "download.bin" {
                                                    self.add_name = inferred;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if ui.button("📋").on_hover_text(tr(lang, "Bağlantıyı kopyala", "Copy URL")).clicked() {
                                ui.ctx().copy_text(self.add_url.clone());
                            }
                        });

                        ui.add_space(8.0);

                        // Rows 2 & 3: 2-column grid (Left: Folder + Filename, Right: Size + Check + Refresh/Settings)
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(395.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.add_dir)
                                            .hint_text(tr(lang, "Kayıt klasörü...", "Save folder..."))
                                            .desired_width(325.0),
                                    );
                                    if ui.button("📁").on_hover_text(tr(lang, "Popup içinde klasörlere gözat", "Browse folders in popup")).clicked() {
                                        if self.add_folder_dropdown == 2 {
                                            self.add_folder_dropdown = 0;
                                        } else {
                                            self.add_browse_path = if self.add_dir.trim().is_empty() {
                                                self.settings.download_dir.clone()
                                            } else {
                                                self.add_dir.clone()
                                            };
                                            self.add_folder_dropdown = 2;
                                        }
                                    }
                                    if ui.button("v").on_hover_text(tr(lang, "Hızlı klasörler", "Quick folders")).clicked() {
                                        self.add_folder_dropdown = if self.add_folder_dropdown == 1 { 0 } else { 1 };
                                    }
                                });

                                ui.add_space(4.0);
                                let dir_ok = !self.add_dir.trim().is_empty() && std::path::Path::new(self.add_dir.trim()).exists();
                                ui.label(
                                    RichText::new(if dir_ok {
                                        tr(lang, "✓ Hedef klasör hazır", "✓ Destination folder ready")
                                    } else {
                                        tr(lang, "⚠ Yeni klasör oluşturulacak", "⚠ Folder will be created")
                                    })
                                    .size(10.5)
                                    .color(if dir_ok { theme::SUCCESS } else { theme::WARNING }),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.add_name)
                                        .hint_text(tr(lang, "Dosya adı (otomatik algılanır)", "File name (auto-detected)"))
                                        .desired_width(395.0),
                                );
                                let trimmed_u = self.add_url.trim();
                                let trimmed_l = trimmed_u.to_ascii_lowercase();
                            let url_valid = !trimmed_u.is_empty() && (trimmed_l.starts_with("http://") || trimmed_l.starts_with("https://") || (trimmed_u.contains('.') && !trimmed_u.contains(' ')));
                                if !trimmed_u.is_empty() && !url_valid {
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(tr(lang, "⚠ Geçerli bir http:// veya https:// adresi girin", "⚠ Enter a valid http:// or https:// URL"))
                                            .size(11.0)
                                            .color(theme::DANGER),
                                    );
                                }
                            });

                            ui.add_space(10.0);
                            ui.vertical_centered(|ui| {
                                ui.set_width(135.0);
                                ui.label(
                                    RichText::new(format!("{} Parça", self.add_conns))
                                        .size(12.0)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new(if self.add_url.trim().is_empty() { "—" } else { "✓" })
                                        .size(13.0)
                                        .color(theme::SUCCESS),
                                );
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("↻").on_hover_text(tr(lang, "Bilgileri yenile", "Refresh info")).clicked() {
                                        if self.add_name.trim().is_empty() {
                                            if let Some(seg) = self.add_url.split('/').filter(|s| !s.is_empty()).last() {
                                                let clean = seg.split('?').next().unwrap_or(seg);
                                                if clean.contains('.') {
                                                    self.add_name = clean.to_string();
                                                }
                                            }
                                        }
                                    }
                                    if ui.button("⚙").on_hover_text(tr(lang, "Bağlantı ve gelişmiş ayarlar", "Connection & advanced settings")).clicked() {
                                        self.add_settings_open = !self.add_settings_open;
                                    }
                                });
                            });
                        });

                        // Visible One-Click Quick Folder Chips (instant selection without leaving popup)
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            let home = std::env::var("USERPROFILE")
                                .or_else(|_| std::env::var("HOME"))
                                .unwrap_or_else(|_| self.settings.download_dir.clone());
                            let home_pb = std::path::PathBuf::from(&home);
                            let chips = [
                                (tr(lang, "İndirilenler", "Downloads"), home_pb.join("Downloads").to_string_lossy().into_owned()),
                                (tr(lang, "Masaüstü", "Desktop"), home_pb.join("Desktop").to_string_lossy().into_owned()),
                                (tr(lang, "Belgeler", "Documents"), home_pb.join("Documents").to_string_lossy().into_owned()),
                                (tr(lang, "Videolar", "Videos"), home_pb.join("Videos").to_string_lossy().into_owned()),
                                ("NOVA", self.settings.download_dir.clone()),
                            ];
                            for (lbl, path) in chips {
                                let active = self.add_dir.eq_ignore_ascii_case(&path);
                                let btn = egui::Button::new(
                                    RichText::new(lbl)
                                        .size(11.5)
                                        .color(if active { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY }),
                                )
                                .fill(if active { Color32::from_rgba_unmultiplied(86, 204, 242, 32) } else { theme::BG_CARD })
                                .stroke(Stroke::new(1.0f32, if active { theme::ACCENT_CYAN } else { theme::BORDER }))
                                .corner_radius(CornerRadius::same(7));
                                if ui.add(btn).clicked() {
                                    self.add_dir = path;
                                    self.add_folder_dropdown = 0;
                                }
                            }
                            let browse_btn = egui::Button::new(
                                RichText::new(tr(lang, "Gözat...", "Browse...")).size(11.5).color(theme::ACCENT_CYAN),
                            )
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0f32, theme::ACCENT_BLUE))
                            .corner_radius(CornerRadius::same(7));
                            if ui.add(browse_btn).clicked() {
                                if self.add_folder_dropdown == 2 {
                                    self.add_folder_dropdown = 0;
                                } else {
                                    self.add_browse_path = if self.add_dir.trim().is_empty() {
                                        self.settings.download_dir.clone()
                                    } else {
                                        self.add_dir.clone()
                                    };
                                    self.add_folder_dropdown = 2;
                                }
                            }
                        });

                        // In-popup Folder Dropdown / Subfolder Browser (never leaves the popup!)
                        if self.add_folder_dropdown == 1 {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(theme::BG_CARD)
                                .stroke(egui::Stroke::new(1.0f32, theme::BORDER))
                                .corner_radius(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    let home = std::env::var("USERPROFILE")
                                        .or_else(|_| std::env::var("HOME"))
                                        .unwrap_or_else(|_| self.settings.download_dir.clone());
                                    let home_pb = std::path::PathBuf::from(&home);
                                    let quick = [
                                        (tr(lang, "İndirilenler", "Downloads"), home_pb.join("Downloads").to_string_lossy().into_owned()),
                                        (tr(lang, "NOVA Klasörü", "NOVA Folder"), self.settings.download_dir.clone()),
                                        (tr(lang, "Masaüstü", "Desktop"), home_pb.join("Desktop").to_string_lossy().into_owned()),
                                        (tr(lang, "Belgeler", "Documents"), home_pb.join("Documents").to_string_lossy().into_owned()),
                                        (tr(lang, "Videolar", "Videos"), home_pb.join("Videos").to_string_lossy().into_owned()),
                                    ];
                                    for (lbl, path) in quick {
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(self.add_dir == path, format!("• {lbl}")).clicked() {
                                                self.add_dir = path.clone();
                                                self.add_folder_dropdown = 0;
                                            }
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(&path).size(10.5).color(theme::TEXT_MUTED));
                                            });
                                        });
                                    }
                                    ui.separator();
                                    if ui.selectable_label(false, tr(lang, "📁 Alt Klasörlere Gözat...", "📁 Browse Subfolders...")).clicked() {
                                        self.add_browse_path = if self.add_dir.trim().is_empty() {
                                            self.settings.download_dir.clone()
                                        } else {
                                            self.add_dir.clone()
                                        };
                                        self.add_folder_dropdown = 2;
                                    }
                                });
                        } else if self.add_folder_dropdown == 2 {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(theme::BG_CARD)
                                .stroke(egui::Stroke::new(1.0f32, theme::BORDER))
                                .corner_radius(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    let cur = std::path::PathBuf::from(&self.add_browse_path);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&self.add_browse_path).size(11.0).color(theme::TEXT_SECONDARY));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.button(tr(lang, "✓ Seç", "✓ Select")).clicked() {
                                                self.add_dir = self.add_browse_path.clone();
                                                self.add_folder_dropdown = 0;
                                            }
                                            if let Some(parent) = cur.parent() {
                                                if ui.button(tr(lang, "⬆ Üst", "⬆ Up")).clicked() {
                                                    self.add_browse_path = parent.to_string_lossy().into_owned();
                                                }
                                            }
                                        });
                                    });
                                    ui.separator();
                                    egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                                        let mut subs = Vec::new();
                                        if let Ok(entries) = std::fs::read_dir(&cur) {
                                            for e in entries.flatten() {
                                                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                                                    let name = e.file_name().to_string_lossy().into_owned();
                                                    if !name.starts_with('.') && !name.starts_with('$') {
                                                        subs.push((name, e.path().to_string_lossy().into_owned()));
                                                    }
                                                }
                                            }
                                        }
                                        subs.sort_by_key(|(n, _)| n.to_lowercase());
                                        if subs.is_empty() {
                                            ui.label(RichText::new(tr(lang, "Alt klasör yok", "No subfolders")).size(11.0).color(theme::TEXT_MUTED));
                                        } else {
                                            for (name, full) in subs {
                                                if ui.selectable_label(false, format!("📁 {name}")).clicked() {
                                                    self.add_browse_path = full;
                                                }
                                            }
                                        }
                                    });
                                });
                        }

                        // Inline Settings Panel inside popup
                        if self.add_settings_open {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(theme::BG_CARD)
                                .stroke(egui::Stroke::new(1.0f32, theme::BORDER))
                                .corner_radius(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(tr(lang, "Bağlantı Sayısı:", "Connections:"));
                                        ui.add(egui::Slider::new(&mut self.add_conns, 1..=32));
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Referer:").size(11.5).color(theme::TEXT_SECONDARY));
                                        ui.add(egui::TextEdit::singleline(&mut self.add_referrer).hint_text("https://...").desired_width(f32::INFINITY));
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Cookie:").size(11.5).color(theme::TEXT_SECONDARY));
                                        ui.add(egui::TextEdit::singleline(&mut self.add_cookies).hint_text("session=...").desired_width(f32::INFINITY));
                                    });
                                });
                        }

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let enqueue_with_start = |app: &mut Self, auto_start: bool| {
                                let mut url = app.add_url.trim().trim_matches('"').to_string();
                                let low_u = url.to_ascii_lowercase();
                                if !url.is_empty() && !low_u.starts_with("http://") && !low_u.starts_with("https://") {
                                    if url.contains('.') && !url.contains(' ') {
                                        url = format!("https://{url}");
                                    }
                                }
                                if !url.is_empty() {
                                    let _ = app.cmd_tx.send(WorkerCmd::Send(IpcRequest::Enqueue {
                                        url,
                                        file_name: if app.add_name.trim().is_empty() {
                                            None
                                        } else {
                                            Some(app.add_name.trim().to_string())
                                        },
                                        destination_dir: Some(app.add_dir.clone()),
                                        connections: Some(app.add_conns),
                                        auto_start,
                                        referrer: if app.add_referrer.trim().is_empty() {
                                            None
                                        } else {
                                            Some(app.add_referrer.trim().to_string())
                                        },
                                        cookies: if app.add_cookies.trim().is_empty() {
                                            None
                                        } else {
                                            Some(app.add_cookies.trim().to_string())
                                        },
                                    }));
                                    app.add_url.clear();
                                    app.add_name.clear();
                                    app.add_referrer.clear();
                                    app.add_cookies.clear();
                                    app.filter = NavFilter::All;
                                    app.search.clear();
                                    app.add_folder_dropdown = 0;
                                    app.add_settings_open = false;
                                    app.modal = ActiveModal::None;
                                }
                            };

                            let trimmed_u = self.add_url.trim();
                            let url_valid = trimmed_u.starts_with("http://") || trimmed_u.starts_with("https://");
                            ui.add_enabled_ui(url_valid, |ui| {
                                if ui.add_sized([84.0, 32.0], egui::Button::new(tr(lang, "Ekle", "Add"))).clicked() {
                                    enqueue_with_start(self, false);
                                }
                                if widgets::gradient_outline_button(ui, tr(lang, "İndir", "Download"), Vec2::new(112.0, 32.0)).clicked()
                                    || (url_submitted && url_valid)
                                {
                                    enqueue_with_start(self, true);
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_sized([84.0, 32.0], egui::Button::new(tr(lang, "İptal", "Cancel"))).clicked() {
                                    self.add_folder_dropdown = 0;
                                    self.add_settings_open = false;
                                    self.modal = ActiveModal::None;
                                }
                            });
                        });
                    });
                if !open {
                    self.add_folder_dropdown = 0;
                    self.add_settings_open = false;
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::BatchUrls => {
                let mut open = true;
                let lang = self.settings.language;
                egui::Window::new(tr(lang, "Toplu URL Ekle", "Batch Add URLs"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(600.0)
                    .max_width(600.0)
                    .show(ctx, |ui| {
                        let extracted = extract_http_urls(&self.batch_text);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "Bağlantıları alt alta veya metin olarak yapıştırın:", "Paste URLs line by line or as raw text:"))
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if !extracted.is_empty() && ui.small_button(tr(lang, "Tekrarları Temizle", "Deduplicate")).clicked() {
                                    let mut seen = HashSet::new();
                                    let uniq: Vec<String> = extracted.iter().filter(|u| seen.insert((*u).clone())).cloned().collect();
                                    self.batch_text = uniq.join("\n");
                                }
                                if ui.small_button(tr(lang, "Panodan Yapıştır", "Paste")).clicked() {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        if let Ok(txt) = cb.get_text() {
                                            if !self.batch_text.trim().is_empty() && !self.batch_text.ends_with('\n') {
                                                self.batch_text.push('\n');
                                            }
                                            self.batch_text.push_str(&txt);
                                        }
                                    }
                                }
                                ui.label(
                                    RichText::new(format!("{} {}", extracted.len(), tr(lang, "geçerli URL", "valid URLs")))
                                        .size(12.0)
                                        .strong()
                                        .color(if extracted.is_empty() {
                                            theme::TEXT_MUTED
                                        } else {
                                            theme::ACCENT_CYAN
                                        }),
                                );
                            });
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut self.batch_text)
                                .hint_text("https://ornek.com/dosya1.zip\nhttps://ornek.com/part[01-12].rar")
                                .desired_rows(9)
                                .desired_width(f32::INFINITY),
                        );

                        ui.add_space(8.0);
                        ui.label(RichText::new("Kayıt Klasörü").color(theme::TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.batch_dir)
                                    .desired_width(470.0),
                            );
                            if ui.button(tr(lang, "Seç...", "Browse...")).clicked() {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    self.batch_dir = path.to_string_lossy().into_owned();
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(tr(lang, "Bağlantı Sayısı:", "Connections:"));
                            ui.add(egui::Slider::new(&mut self.batch_conns, 1..=32));
                        });
                        ui.add_space(4.0);
                        widgets::toggle_switch(
                            ui,
                            &mut self.batch_auto_start,
                            tr(lang, "Otomatik Başlat", "Auto Start"),
                            tr(lang, "Eklenen tüm bağlantıları sırayla indir", "Download all queued URLs sequentially"),
                        );

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let btn_label = if extracted.is_empty() {
                                tr(lang, "Kuyruğa Ekle", "Add to Queue").to_string()
                            } else {
                                format!("{} ({})", tr(lang, "Kuyruğa Ekle", "Add to Queue"), extracted.len())
                            };
                            if widgets::primary_button(ui, &btn_label).clicked() {
                                if extracted.is_empty() {
                                    self.toast = Some((
                                        tr(lang, "Geçerli http:// veya https:// bağlantısı bulunamadı.", "No valid http:// or https:// URLs found.").into(),
                                        true,
                                        Instant::now(),
                                    ));
                                } else {
                                    let _ = self.cmd_tx.send(WorkerCmd::Send(
                                        IpcRequest::EnqueueBatch {
                                            urls: extracted,
                                            destination_dir: Some(self.batch_dir.clone()),
                                            connections: Some(self.batch_conns),
                                            auto_start: self.batch_auto_start,
                                        },
                                    ));
                                    self.batch_text.clear();
                                    self.modal = ActiveModal::None;
                                }
                            }
                            if ui.button(tr(lang, "Temizle", "Clear")).clicked() {
                                self.batch_text.clear();
                            }
                            if ui.button(tr(lang, "Kapat", "Close")).clicked() {
                                self.modal = ActiveModal::None;
                            }
                        });
                    });
                if !open {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::LinkCollector => {
                let mut open = true;
                let lang = self.settings.language;
                egui::Window::new(tr(lang, "Link Collector & PrivateBin Çözücü", "Link Collector & PrivateBin Extractor"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(700.0)
                    .max_width(700.0)
                    .show(ctx, |ui| {
                        ui.label(
                            RichText::new(tr(lang, "Sayfa veya şifreli PrivateBin bağlantısı:", "Webpage or encrypted PrivateBin URL:"))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.horizontal(|ui| {
                            let url_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.collector_url)
                                    .hint_text("https://...")
                                    .desired_width(455.0),
                            );
                            if url_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                self.start_collector_search();
                            }
                            if ui.button("📋").on_hover_text(tr(lang, "Panodan yapıştır", "Paste from clipboard")).clicked() {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    if let Ok(txt) = cb.get_text() {
                                        self.collector_url = txt.trim().to_string();
                                    }
                                }
                            }
                            let btn_lbl = if self.collector_busy { tr(lang, "Çözülüyor...", "Extracting...") } else { tr(lang, "Bağlantıları Bul", "Find Links") };
                            if widgets::primary_button(ui, btn_lbl).clicked() && !self.collector_busy {
                                self.start_collector_search();
                            }
                        });

                        if self.collector_busy {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(tr(lang, "Sayfa taranıyor ve şifreli linkler çözülüyor...", "Scanning page and decrypting links..."))
                                        .color(theme::ACCENT_CYAN),
                                );
                            });
                        }

                        if let Some(err) = &self.collector_error {
                            ui.add_space(6.0);
                            ui.label(RichText::new(format!("{}: {err}", tr(lang, "Hata", "Error"))).color(theme::DANGER).strong());
                        }

                        if let Some(title) = &self.collector_title {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(title).color(theme::ACCENT_CYAN).strong());
                                ui.label(
                                    RichText::new(format!("• {} {}", self.collector_links.len(), tr(lang, "bağlantı", "links")))
                                        .size(11.5)
                                        .color(theme::TEXT_SECONDARY),
                                );
                            });
                        }

                        if !self.collector_links.is_empty() {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.collector_filter)
                                        .hint_text(tr(lang, "Bulunan linklerde filtrele (ör. .part01, mediafire, pdf)...", "Filter extracted links (e.g. .part01, mediafire, pdf)..."))
                                        .desired_width(460.0),
                                );
                                if ui.small_button(tr(lang, "Filtrelenenleri Seç", "Select Filtered")).clicked() {
                                    let fq = self.collector_filter.trim().to_ascii_lowercase();
                                    for l in &mut self.collector_links {
                                        l.selected = fq.is_empty()
                                            || l.file_name.to_ascii_lowercase().contains(&fq)
                                            || l.url.to_ascii_lowercase().contains(&fq)
                                            || l.host.to_ascii_lowercase().contains(&fq);
                                    }
                                }
                                if ui.small_button(tr(lang, "Temizle", "Clear")).clicked() {
                                    self.collector_links.clear();
                                    self.collector_title = None;
                                    self.collector_error = None;
                                    self.collector_searched = false;
                                }
                            });
                        } else if self.collector_searched && !self.collector_busy && self.collector_error.is_none() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tr(lang, "Bu sayfada indirilebilir dosya bağlantısı bulunamadı.", "No downloadable links found on this page."))
                                    .color(theme::WARNING),
                            );
                        }

                        ui.add_space(6.0);
                        let filter_q = self.collector_filter.trim().to_ascii_lowercase();
                        egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
                            for link in &mut self.collector_links {
                                if !filter_q.is_empty()
                                    && !link.file_name.to_ascii_lowercase().contains(&filter_q)
                                    && !link.host.to_ascii_lowercase().contains(&filter_q)
                                    && !link.url.to_ascii_lowercase().contains(&filter_q)
                                {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut link.selected, "");
                                    ui.label(RichText::new(&link.file_name).strong());
                                    ui.label(
                                        RichText::new(format!("[{}]", link.kind))
                                            .size(10.5)
                                            .color(theme::ACCENT_CYAN),
                                    );
                                    ui.label(
                                        RichText::new(format!("({})", link.host))
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                })
                                .response
                                .on_hover_text(&link.url);
                            }
                        });

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "Kayıt:", "Save to:")).color(theme::TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.collector_dir)
                                    .desired_width(490.0),
                            );
                            if ui.button(tr(lang, "Seç...", "Browse...")).clicked() {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    self.collector_dir = path.to_string_lossy().into_owned();
                                }
                            }
                        });

                        ui.add_space(8.0);
                        let selected_count = self.collector_links.iter().filter(|l| l.selected).count();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "Tümünü Seç", "Select All")).clicked() {
                                for l in &mut self.collector_links {
                                    l.selected = true;
                                }
                            }
                            if ui.button(tr(lang, "Seçimi Kaldır", "Deselect All")).clicked() {
                                for l in &mut self.collector_links {
                                    l.selected = false;
                                }
                            }
                            if ui.button(tr(lang, "Seçilenleri Kopyala", "Copy Selected")).clicked() {
                                let urls: Vec<String> = self
                                    .collector_links
                                    .iter()
                                    .filter(|l| l.selected)
                                    .map(|l| l.url.clone())
                                    .collect();
                                if !urls.is_empty() {
                                    ctx.copy_text(urls.join("\n"));
                                    self.toast = Some((
                                        format!("{} URL {}", urls.len(), tr(lang, "panoya kopyalandı.", "copied to clipboard.")),
                                        false,
                                        Instant::now(),
                                    ));
                                }
                            }
                            let dl_lbl = format!("{} ({selected_count})", tr(lang, "Seçilenleri İndir", "Download Selected"));
                            if widgets::primary_button(ui, &dl_lbl).clicked() {
                                let urls: Vec<String> = self
                                    .collector_links
                                    .iter()
                                    .filter(|l| l.selected)
                                    .map(|l| l.url.clone())
                                    .collect();
                                if urls.is_empty() {
                                    self.toast = Some((
                                        tr(lang, "Lütfen en az bir bağlantı seçin.", "Please select at least one link.").into(),
                                        true,
                                        Instant::now(),
                                    ));
                                } else {
                                    let _ = self.cmd_tx.send(WorkerCmd::Send(
                                        IpcRequest::EnqueueBatch {
                                            urls,
                                            destination_dir: Some(self.collector_dir.clone()),
                                            connections: Some(self.settings.default_connections),
                                            auto_start: true,
                                        },
                                    ));
                                    self.modal = ActiveModal::None;
                                }
                            }
                            if ui.button(tr(lang, "Kapat", "Close")).clicked() {
                                self.modal = ActiveModal::None;
                            }
                        });
                    });
                if !open {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::SegmentDetail => {}
            ActiveModal::Extensions => {
                let mut open = true;
                let lang = self.settings.language;
                let base = install_dir().join("extensions");
                let chrome_path = base.join("chromium");
                let firefox_path = base.join("firefox");
                let chrome_ready = chrome_path.join("manifest.json").exists();
                let firefox_ready = firefox_path.join("manifest.json").exists();
                let mut close_after = ctx.input(|i| i.key_pressed(egui::Key::Escape));

                let screen = ctx.screen_rect();
                let ext_w = (screen.width() - 48.0).clamp(460.0, 650.0);
                let ext_h = (screen.height() - 48.0).clamp(320.0, 560.0);
                let ext_scroll_h = (ext_h - 118.0).max(160.0);

                egui::Window::new(tr(lang, "Tarayıcı Eklentileri Kurulumu", "Browser Extensions Setup"))
                    .id(egui::Id::new("nova_browser_ext_modal"))
                    .title_bar(false)
                    .collapsible(false)
                    .resizable(false)
                    .constrain_to(screen.shrink(12.0))
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .fixed_size(Vec2::new(ext_w, ext_h))
                    .show(ctx, |ui| {
                        // Pinned header
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "Tarayıcı Eklentileri Kurulumu", "Browser Extensions Setup"))
                                    .size(15.0)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(RichText::new(tr(lang, "X Kapat", "X Close")).size(12.0)).clicked() {
                                    close_after = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .id_salt("browser_ext_scroll")
                            .auto_shrink([false, false])
                            .max_height(ext_scroll_h)
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_min_width((ext_w - 28.0).max(320.0));
                                    ui.set_max_width((ext_w - 28.0).max(320.0));
                        // Top readiness status strip
                        egui::Frame::new()
                            .fill(theme::BG_CARD_ELEVATED)
                            .stroke(Stroke::new(1.0f32, theme::BORDER))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    let (ag_dot, ag_col) = if self.agent_connected {
                                        (tr(lang, "● Ajan Bağlı", "● Agent Connected"), theme::SUCCESS)
                                    } else {
                                        (tr(lang, "● Ajan Bağlı Değil", "● Agent Disconnected"), theme::WARNING)
                                    };
                                    ui.label(RichText::new(ag_dot).size(11.0).strong().color(ag_col));
                                    ui.label(RichText::new("•").color(theme::BORDER));
                                    ui.label(
                                        RichText::new(if chrome_ready {
                                            tr(lang, "Chromium Paketi Hazır", "Chromium Bundle Ready")
                                        } else {
                                            tr(lang, "Chromium Klasörü Bulunamadı", "Chromium Folder Missing")
                                        })
                                        .size(11.0)
                                        .color(if chrome_ready { theme::ACCENT_CYAN } else { theme::WARNING }),
                                    );
                                    ui.label(RichText::new("•").color(theme::BORDER));
                                    ui.label(
                                        RichText::new(if firefox_ready {
                                            tr(lang, "Firefox Paketi Hazır", "Firefox Bundle Ready")
                                        } else {
                                            tr(lang, "Firefox Klasörü Bulunamadı", "Firefox Folder Missing")
                                        })
                                        .size(11.0)
                                        .color(if firefox_ready { theme::ACCENT_CYAN } else { theme::WARNING }),
                                    );
                                });
                            });

                        ui.add_space(8.0);
                        setting_card(ui, tr(lang, "Chrome Web Mağazası (Önerilen - Tek Tık)", "Chrome Web Store (Recommended - 1-Click)"), |ui| {
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "NOVA Download Manager Connector Chrome Web Mağazası'nda yayında. Chrome, Edge veya Brave üzerinden tek tıkla kurabilirsiniz.",
                                    "NOVA Download Manager Connector is live on the Chrome Web Store. Install in 1 click on Chrome, Edge, or Brave.",
                                ))
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if widgets::primary_button(ui, tr(lang, "Chrome Web Mağazası'ndan Kur", "Install from Chrome Web Store")).clicked() {
                                    open::that("https://chromewebstore.google.com/detail/dlnkjcedhenbplnmepgbegdgjoefkcmj");
                                }
                                if ui.button(tr(lang, "Mağaza ID Kopyala", "Copy Store ID")).clicked() {
                                    ctx.copy_text("dlnkjcedhenbplnmepgbegdgjoefkcmj".to_string());
                                    self.toast = Some((tr(lang, "Eklenti ID panoya kopyalandı.", "Extension ID copied to clipboard.").into(), false, Instant::now()));
                                }
                            });
                        });

                        ui.add_space(8.0);
                        setting_card(ui, tr(lang, "Chrome / Edge / Brave (Yerel Geliştirici Modu)", "Chrome / Edge / Brave (Local Developer Mode)"), |ui| {
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "1. Tarayıcı adresini kopyalayıp açın  2. Sağ üstten Geliştirici Modu'nu etkinleştirin  3. 'Paketlenmemiş öğe yükle' ile aşağıdaki klasörü seçin.",
                                    "1. Copy and open browser extensions URL  2. Enable Developer Mode  3. Click 'Load unpacked' and select the folder below.",
                                ))
                                .size(11.0)
                                .color(theme::TEXT_SECONDARY),
                            );
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(chrome_path.to_string_lossy().as_ref())
                                            .size(11.0)
                                            .monospace()
                                            .color(theme::ACCENT_CYAN),
                                    )
                                    .fill(theme::BG_INPUT)
                                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                                    .corner_radius(CornerRadius::same(5)),
                                )
                                .on_hover_text(tr(lang, "Tıklayınca klasör yolunu kopyalar", "Click to copy folder path"))
                                .clicked()
                            {
                                ctx.copy_text(chrome_path.to_string_lossy().into_owned());
                                self.toast = Some((tr(lang, "Klasör yolu panoya kopyalandı.", "Folder path copied to clipboard.").into(), false, Instant::now()));
                            }
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if widgets::primary_button(ui, tr(lang, "Eklenti Klasörünü Aç", "Open Extension Folder")).clicked() {
                                    open::that(&chrome_path);
                                }
                                if ui.button("chrome://extensions").clicked() {
                                    ctx.copy_text("chrome://extensions".to_string());
                                    self.toast = Some((tr(lang, "chrome://extensions kopyalandı! Adres çubuğuna Ctrl+V yapın.", "chrome://extensions copied! Paste in address bar.").into(), false, Instant::now()));
                                }
                                if ui.button("edge://extensions").clicked() {
                                    ctx.copy_text("edge://extensions".to_string());
                                    self.toast = Some((tr(lang, "edge://extensions kopyalandı.", "edge://extensions copied.").into(), false, Instant::now()));
                                }
                                if ui.button("brave://extensions").clicked() {
                                    ctx.copy_text("brave://extensions".to_string());
                                    self.toast = Some((tr(lang, "brave://extensions kopyalandı.", "brave://extensions copied.").into(), false, Instant::now()));
                                }
                                if ui.button("GitHub Releases").clicked() {
                                    open::that("https://github.com/rea2721k/NOVA-Download-Manager-Rust/releases");
                                }
                            });
                        });

                        ui.add_space(8.0);
                        setting_card(ui, "Firefox (about:debugging)", |ui| {
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "about:debugging#/runtime/this-firefox -> 'Bu Firefox' -> 'Geçici Eklenti Yükle' ile klasördeki manifest.json dosyasını seçin.",
                                    "Open about:debugging#/runtime/this-firefox -> 'This Firefox' -> 'Load Temporary Add-on' and select manifest.json inside the folder.",
                                ))
                                .size(11.0)
                                .color(theme::TEXT_SECONDARY),
                            );
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(firefox_path.to_string_lossy().as_ref())
                                            .size(11.0)
                                            .monospace()
                                            .color(theme::ACCENT_CYAN),
                                    )
                                    .fill(theme::BG_INPUT)
                                    .stroke(Stroke::new(1.0f32, theme::BORDER))
                                    .corner_radius(CornerRadius::same(5)),
                                )
                                .on_hover_text(tr(lang, "Tıklayınca klasör yolunu kopyalar", "Click to copy folder path"))
                                .clicked()
                            {
                                ctx.copy_text(firefox_path.to_string_lossy().into_owned());
                                self.toast = Some((tr(lang, "Firefox eklenti yolu panoya kopyalandı.", "Firefox extension path copied.").into(), false, Instant::now()));
                            }
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if widgets::primary_button(ui, tr(lang, "Eklenti Klasörünü Aç", "Open Extension Folder")).clicked() {
                                    open::that(&firefox_path);
                                }
                                if ui.button(tr(lang, "about:debugging Kopyala", "Copy about:debugging")).clicked() {
                                    ctx.copy_text("about:debugging#/runtime/this-firefox".to_string());
                                    self.toast = Some((tr(lang, "about:debugging kopyalandı.", "about:debugging copied.").into(), false, Instant::now()));
                                }
                                if ui.button(tr(lang, "Yolu Kopyala", "Copy Path")).clicked() {
                                    ctx.copy_text(firefox_path.to_string_lossy().into_owned());
                                    self.toast = Some((tr(lang, "Firefox eklenti yolu panoya kopyalandı.", "Firefox extension path copied.").into(), false, Instant::now()));
                                }
                            });
                        });

                                });
                            });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::primary_button(ui, tr(lang, "Kapat", "Close")).clicked() {
                                close_after = true;
                            }
                        });
                    });
                if !open || close_after {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::Settings => {
                let mut open = true;
                let mut close_after = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                let screen = ctx.screen_rect();
                let modal_w = (screen.width() - 48.0).clamp(520.0, 720.0);
                let modal_h = (screen.height() - 48.0).clamp(320.0, 560.0);
                let body_h = (modal_h - 118.0).max(160.0);
                let content_w = (modal_w - 208.0).max(300.0);

                egui::Window::new(tr(self.settings.language, "NOVA Ayarlar Merkezi", "NOVA Settings"))
                    .id(egui::Id::new("nova_settings_modal"))
                    .title_bar(false)
                    .collapsible(false)
                    .resizable(false)
                    .constrain_to(screen.shrink(12.0))
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .fixed_size(Vec2::new(modal_w, modal_h))
                    .show(ctx, |ui| {
                        // Pinned header
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(self.settings.language, "NOVA Ayarlar Merkezi", "NOVA Settings"))
                                    .size(15.0)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(RichText::new(tr(self.settings.language, "X Kapat", "X Close")).size(12.0)).clicked() {
                                    close_after = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(6.0);

                        ui.horizontal_top(|ui| {
                            // Left vertical tab rail
                            ui.vertical(|ui| {
                                ui.set_width(156.0);
                                settings_rail_btn(ui, &mut self.settings_tab, SettingsTab::General, tr(self.settings.language, "Genel", "General"));
                                settings_rail_btn(ui, &mut self.settings_tab, SettingsTab::ConnectionSpeed, tr(self.settings.language, "Bağlantı & Hız", "Connection & Speed"));
                                settings_rail_btn(ui, &mut self.settings_tab, SettingsTab::NetworkProxy, tr(self.settings.language, "Ağ & Proxy", "Network & Proxy"));
                                settings_rail_btn(ui, &mut self.settings_tab, SettingsTab::BrowserSystem, tr(self.settings.language, "Tarayıcı & Sistem", "Browser & System"));
                            });

                            ui.separator();

                            // Right scrollable content area
                            egui::ScrollArea::vertical()
                                .id_salt("settings_content_scroll")
                                .auto_shrink([false, false])
                                .max_height(body_h)
                                .min_scrolled_height(body_h.min(260.0))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                    ui.set_min_width(content_w);
                                    ui.set_max_width(content_w);

                                    match self.settings_tab {
                                    SettingsTab::General => {
                                        let lang = self.settings.language;
                                        setting_card(ui, tr(lang, "İndirme Klasörü", "Download Folder"), |ui| {
                                            ui.label(
                                                RichText::new(tr(lang, "Tarayıcıdan veya uygulama içinden başlatılan tüm indirmelerin varsayılan hedefi", "Default destination for all browser and in-app downloads"))
                                                    .size(11.0)
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.settings.download_dir)
                                                        .desired_width(340.0),
                                                );
                                                if ui.button(tr(lang, "Seç...", "Browse...")).clicked() {
                                                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                                        self.settings.download_dir = path.to_string_lossy().into_owned();
                                                    }
                                                }
                                                if ui.button(tr(lang, "Aç", "Open")).clicked() {
                                                    open::that(&self.settings.download_dir);
                                                }
                                            });
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Başlangıç Davranışı", "Startup"), |ui| {
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.start_with_windows,
                                                tr(lang, "Windows ile Otomatik Başlat", "Launch with Windows"),
                                                tr(lang, "Arka plan indirme ajanını sistem açılışında hazır tutar", "Keeps background download agent ready on system startup"),
                                            );
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Tüm İndirmeler Bitince", "When All Downloads Finish"), |ui| {
                                            ui.horizontal(|ui| {
                                                ui.selectable_value(&mut self.settings.post_download_action, PostDownloadAction::None, tr(lang, "Hiçbir Şey Yapma", "Do Nothing"));
                                                ui.selectable_value(&mut self.settings.post_download_action, PostDownloadAction::Sleep, tr(lang, "Uyku Moduna Al", "Sleep"));
                                                ui.selectable_value(&mut self.settings.post_download_action, PostDownloadAction::Shutdown, tr(lang, "Bilgisayarı Kapat (30 sn)", "Shutdown (30s)"));
                                            });
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Otomasyon, Bildirim & Dil", "Automation, Sound & Language"), |ui| {
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.auto_retry_network,
                                                tr(lang, "Ağ Kopmasında Otomatik Devam", "Auto-Resume on Network Drop"),
                                                tr(lang, "Bağlantı kesilip geldiğinde hatalı indirmeleri otomatik sürdürür", "Automatically retries failed downloads after network errors"),
                                            );
                                            ui.add_space(4.0);
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.sound_on_complete,
                                                tr(lang, "Tamamlanınca Sesli Bildirim", "Completion Sound"),
                                                tr(lang, "İndirme bittiğinde sistem bildirim sesi çalar", "Plays notification chime when a download completes"),
                                            );
                                            ui.add_space(4.0);
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.schedule_enabled,
                                                tr(lang, "Zamanlayıcı", "Scheduler"),
                                                tr(lang, "Belirtilen saat aralığında indirmeleri otomatik başlatır ve duraklatır", "Automatically starts and pauses downloads on a daily schedule"),
                                            );
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(RichText::new(tr(lang, "Başlat", "Start")).size(11.0).color(theme::TEXT_SECONDARY));
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.settings.schedule_start_hhmm)
                                                        .hint_text("02:00")
                                                        .desired_width(58.0),
                                                );
                                                ui.label(RichText::new(tr(lang, "Duraklat", "Pause")).size(11.0).color(theme::TEXT_SECONDARY));
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.settings.schedule_end_hhmm)
                                                        .hint_text("08:00")
                                                        .desired_width(58.0),
                                                );
                                                ui.label(RichText::new("(HH:MM)").size(11.0).color(theme::TEXT_MUTED));
                                            });
                                            ui.add_space(4.0);
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.auto_open_completed,
                                                tr(lang, "Biten Dosyayı Otomatik Aç", "Auto-Open Completed Files"),
                                                tr(lang, "İndirme tamamlandığında dosyayı varsayılan uygulamayla açar", "Opens finished file with default app upon completion"),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(tr(lang, "Ek Klasör Kuralları:", "Extra Folder Rules:")).size(11.0).color(theme::TEXT_SECONDARY));
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.settings.custom_folder_rules)
                                                        .hint_text("iso,zip=D:/Arsiv;mp4=D:/Video")
                                                        .desired_width(250.0),
                                                );
                                            });
                                            ui.add_space(6.0);
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Arayüz Ölçeği:", "UI Scale:"));
                                                for (val, lbl) in [(0.85f32, "%85"), (1.0, "%100"), (1.10, "%110"), (1.15, "%115"), (1.25, "%125")] {
                                                    if ui.selectable_label((self.settings.ui_scale - val).abs() < 0.02, lbl).clicked() {
                                                        self.settings.ui_scale = val;
                                                    }
                                                }
                                            });
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Arayüz Dili:", "Interface Language:"));
                                                ui.selectable_value(&mut self.settings.language, AppLang::Tr, "Türkçe");
                                                ui.selectable_value(&mut self.settings.language, AppLang::En, "English");
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if let Some((ref tag, ref url)) = self.update_available.clone() {
                                                        let btn_txt = if self.update_downloading {
                                                            tr(lang, "Kurulum indiriliyor...", "Downloading setup...").to_string()
                                                        } else {
                                                            format!("⬆ {} ({tag})", tr(lang, "Şimdi Güncelle", "Update Now"))
                                                        };
                                                        if ui.small_button(btn_txt).clicked() && !self.update_downloading {
                                                            self.update_downloading = true;
                                                            let _ = self.cmd_tx.send(WorkerCmd::InstallUpdate(url.clone()));
                                                        }
                                                    }
                                                    let check_lbl = if self.update_checking {
                                                        tr(lang, "Kontrol ediliyor...", "Checking...")
                                                    } else {
                                                        tr(lang, "Güncellemeleri Denetle", "Check for Updates")
                                                    };
                                                    if ui.small_button(check_lbl).clicked() && !self.update_checking {
                                                        self.update_checking = true;
                                                        let _ = self.cmd_tx.send(WorkerCmd::CheckUpdate { silent: false });
                                                    }
                                                    ui.label(RichText::new(current_app_tag()).size(11.0).color(theme::TEXT_MUTED));
                                                });
                                            });
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(format!("{}: {}", tr(lang, "Veritabanı", "Database"), nova_core::db_path().display()))
                                                    .size(10.5)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        });
                                    }
                                    SettingsTab::ConnectionSpeed => {
                                        let lang = self.settings.language;
                                        setting_card(ui, tr(lang, "Çoklu Parça ve Eşzamanlılık", "Multi-Segment & Concurrency"), |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Eşzamanlı İndirme Limiti:", "Max Concurrent Downloads:"));
                                                ui.add(egui::Slider::new(&mut self.settings.max_concurrent_downloads, 1..=8));
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Varsayılan Parça Sayısı:", "Default Connections:"));
                                                ui.add(egui::Slider::new(&mut self.settings.default_connections, 1..=32));
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Otomatik Yeniden Deneme:", "Max Retries:"));
                                                ui.add(egui::Slider::new(&mut self.settings.max_retries, 0..=10));
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Ağ Kopması Tekrar Sınırı:", "Auto-Retry Cap:"));
                                                ui.add(egui::Slider::new(&mut self.settings.max_auto_retries, 1..=10));
                                            });
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Bant Genişliği Sınırı", "Bandwidth Limit"), |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(tr(lang, "Genel Hız Limiti (KB/s, 0 = Limitsiz):", "Global Speed Limit (KB/s, 0 = Unlimited):"));
                                                ui.add(
                                                    egui::DragValue::new(&mut self.settings.speed_limit_kbps)
                                                        .speed(128.0)
                                                        .range(0..=1_000_000),
                                                );
                                            });
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                if ui.small_button(tr(lang, "Limitsiz", "Unlimited")).clicked() {
                                                    self.settings.speed_limit_kbps = 0;
                                                }
                                                if ui.small_button("1 MB/s").clicked() {
                                                    self.settings.speed_limit_kbps = 1024;
                                                }
                                                if ui.small_button("5 MB/s").clicked() {
                                                    self.settings.speed_limit_kbps = 5120;
                                                }
                                                if ui.small_button("10 MB/s").clicked() {
                                                    self.settings.speed_limit_kbps = 10240;
                                                }
                                                if ui.small_button("25 MB/s").clicked() {
                                                    self.settings.speed_limit_kbps = 25600;
                                                }
                                                if ui.small_button("50 MB/s").clicked() {
                                                    self.settings.speed_limit_kbps = 51200;
                                                }
                                            });
                                        });
                                    }
                                    SettingsTab::NetworkProxy => {
                                        let lang = self.settings.language;
                                        setting_card(ui, tr(lang, "Proxy Sunucusu", "Proxy Server"), |ui| {
                                            ui.label(
                                                RichText::new(tr(lang, "HTTP veya SOCKS5 proxy adresi (ör. http://127.0.0.1:8080)", "HTTP or SOCKS5 proxy URL (e.g. http://127.0.0.1:8080)"))
                                                    .size(11.0)
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            ui.add(
                                                egui::TextEdit::singleline(&mut self.settings.proxy_url)
                                                    .hint_text(tr(lang, "Boş bırakılırsa doğrudan bağlantı kullanılır", "Leave empty for direct connection"))
                                                    .desired_width(f32::INFINITY),
                                            );
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, "HTTP User-Agent", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut self.settings.custom_user_agent)
                                                    .desired_width(f32::INFINITY),
                                            );
                                            ui.add_space(4.0);
                                            if ui.small_button(tr(lang, "Varsayılan Chrome User-Agent'a Sıfırla", "Reset to Default Chrome User-Agent")).clicked() {
                                                self.settings.custom_user_agent = AppSettings::default().custom_user_agent;
                                            }
                                        });
                                    }
                                    SettingsTab::BrowserSystem => {
                                        let lang = self.settings.language;
                                        let base = install_dir().join("extensions");
                                        let chrome_path = base.join("chromium");
                                        setting_card(ui, tr(lang, "Pano İzleme", "Clipboard Monitor"), |ui| {
                                            widgets::toggle_switch(
                                                ui,
                                                &mut self.settings.clipboard_monitor,
                                                tr(lang, "Panoya Kopyalanan Linkleri Otomatik Yakala", "Auto-Capture Copied Links"),
                                                tr(lang, "Arşiv, kurulum ve desteklenen hoster linkleri kopyalanınca indirme penceresini açar", "Opens add-download dialog when archive/installer URLs are copied"),
                                            );
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Tarayıcı & Veri Klasörleri", "Browser & Data Folders"), |ui| {
                                            ui.label(
                                                RichText::new(chrome_path.to_string_lossy().as_ref())
                                                    .size(11.0)
                                                    .color(theme::ACCENT_CYAN),
                                            );
                                            ui.add_space(6.0);
                                            ui.horizontal(|ui| {
                                                if ui.button(tr(lang, "Eklenti Kurulumu", "Extensions Setup")).clicked() {
                                                    self.modal = ActiveModal::Extensions;
                                                }
                                                if ui.button(tr(lang, "Veri & Ayar Klasörünü Aç", "Open Data & Settings Folder")).clicked() {
                                                    open::that(data_dir());
                                                }
                                                if ui.button(tr(lang, "Ayarları JSON Kopyala", "Copy Settings JSON")).clicked() {
                                                    if let Ok(json_s) = serde_json::to_string_pretty(&self.settings) {
                                                        ctx.copy_text(json_s);
                                                        self.toast = Some((tr(lang, "Ayarlar JSON olarak panoya kopyalandı.", "Settings copied as JSON.").into(), false, Instant::now()));
                                                    }
                                                }
                                            });
                                        });
                                        ui.add_space(10.0);
                                        setting_card(ui, tr(lang, "Programı Kaldır", "Uninstall NOVA"), |ui| {
                                            ui.label(
                                                RichText::new(tr(lang, "NOVA'yı, arka plan ajanını ve kayıt defteri girdilerini temizler.", "Removes NOVA, background agent, and Windows registry entries."))
                                                    .size(11.0)
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            ui.add_space(4.0);
                                            if widgets::danger_button(ui, tr(lang, "Programı Kaldır (Tam Temizlik)", "Uninstall NOVA (Full Clean)")).clicked() {
                                                if let Some(uninstaller) = nova_ipc::find_sibling_exe("nova-installer.exe") {
                                                    let _ = std::process::Command::new(uninstaller)
                                                        .arg("--uninstall")
                                                        .spawn();
                                                    std::process::exit(0);
                                                } else {
                                                    self.toast = Some((tr(lang, "Kaldırıcı bulunamadı (nova-installer.exe)", "Uninstaller not found (nova-installer.exe)").into(), true, Instant::now()));
                                                }
                                            }
                                        });
                                    }
                                    }
                                    });
                                });
                        });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if widgets::primary_button(ui, tr(self.settings.language, "Ayarları Kaydet", "Save Settings")).clicked() {
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::UpdateSettings {
                                    settings: self.settings.clone(),
                                }));
                                close_after = true;
                            }
                            if ui.button(tr(self.settings.language, "Varsayılana Sıfırla", "Reset Defaults")).clicked() {
                                self.settings = AppSettings::default();
                                self.toast = Some((tr(self.settings.language, "Varsayılan ayarlar yüklendi (kaydetmek için 'Ayarları Kaydet'e basın).", "Defaults loaded (click Save Settings to apply).").into(), false, Instant::now()));
                            }
                            if ui.button(tr(self.settings.language, "Kapat", "Close")).clicked() {
                                close_after = true;
                            }
                        });
                    });
                if !open || close_after {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::RefreshUrl => {
                let mut open = true;
                let lang = self.settings.language;
                let mut close_after = false;
                egui::Window::new(tr(lang, "İndirme Adresini Yenile", "Refresh Download URL"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(520.0)
                    .show(ctx, |ui| {
                        ui.label(
                            RichText::new(tr(lang, "Süresi dolan link yerine yeni bağlantıyı yapıştırın; mevcut indirilen parçalar korunur.", "Paste a fresh URL to resume without losing downloaded segments."))
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(8.0);
                        ui.add(egui::TextEdit::singleline(&mut self.refresh_url_input).desired_width(f32::INFINITY));
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if widgets::primary_button(ui, tr(lang, "Güncelle ve Devam Et", "Update & Resume")).clicked() {
                                let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::RefreshUrl {
                                    id: self.refresh_id.clone(),
                                    new_url: self.refresh_url_input.clone(),
                                }));
                                close_after = true;
                            }
                            if ui.button(tr(lang, "İptal", "Cancel")).clicked() {
                                close_after = true;
                            }
                        });
                    });
                if !open || close_after {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::HashCheck => {
                let mut open = true;
                let lang = self.settings.language;
                let mut close_after = false;
                egui::Window::new(tr(lang, "SHA-256 Bütünlük Doğrulama", "SHA-256 Integrity Check"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(540.0)
                    .show(ctx, |ui| {
                        ui.label(RichText::new(&self.hash_target_name).strong().color(theme::TEXT_PRIMARY));
                        ui.add_space(8.0);
                        if self.hash_busy {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(tr(lang, "SHA-256 hesaplanıyor...", "Computing SHA-256..."));
                            });
                        } else if let Some(ref actual) = self.hash_computed {
                            ui.label(RichText::new(tr(lang, "Hesaplanan SHA-256:", "Computed SHA-256:")).size(11.5).color(theme::TEXT_SECONDARY));
                            let mut actual_copy = actual.clone();
                            ui.add(egui::TextEdit::singleline(&mut actual_copy).desired_width(f32::INFINITY));
                            ui.add_space(6.0);
                            ui.label(RichText::new(tr(lang, "Beklenen SHA-256 (isteğe bağlı):", "Expected SHA-256 (optional):")).size(11.5).color(theme::TEXT_SECONDARY));
                            ui.add(egui::TextEdit::singleline(&mut self.hash_expected).desired_width(f32::INFINITY));
                            let exp = self.hash_expected.trim().to_ascii_lowercase();
                            if !exp.is_empty() {
                                ui.add_space(6.0);
                                if exp == *actual {
                                    ui.label(RichText::new(tr(lang, "Eşleşti — Dosya bütünlüğü doğrulandı.", "Match — File integrity verified.")).strong().color(theme::SUCCESS));
                                } else {
                                    ui.label(RichText::new(tr(lang, "Uyuşmuyor — Hash değerleri farklı!", "Mismatch — Hashes do not match!")).strong().color(theme::DANGER));
                                }
                            }
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if let Some(ref actual) = self.hash_computed {
                                if ui.button(tr(lang, "Hash'i Kopyala", "Copy Hash")).clicked() {
                                    ctx.copy_text(actual.clone());
                                    self.toast = Some((tr(lang, "SHA-256 panoya kopyalandı.", "SHA-256 copied to clipboard.").into(), false, Instant::now()));
                                }
                            }
                            if ui.button(tr(lang, "Kapat", "Close")).clicked() {
                                close_after = true;
                            }
                        });
                    });
                if !open || close_after {
                    self.modal = ActiveModal::None;
                }
            }
            ActiveModal::Shortcuts => {
                let mut open = true;
                let lang = self.settings.language;
                let mut close_after = false;
                egui::Window::new(tr(lang, "Klavye Kısayolları", "Keyboard Shortcuts"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .default_width(440.0)
                    .show(ctx, |ui| {
                        egui::Grid::new("nova_shortcuts_grid")
                            .num_columns(2)
                            .spacing([28.0, 8.0])
                            .show(ui, |ui| {
                                let shortcuts = [
                                    ("Ctrl + N", tr(lang, "Yeni URL İndirmesi Ekle", "Add New URL Download")),
                                    ("Ctrl + B", tr(lang, "Toplu URL Ekle", "Batch Add URLs")),
                                    ("Ctrl + L", tr(lang, "Link Collector Aç", "Open Link Collector")),
                                    ("Ctrl + F", tr(lang, "Arama Kutusuna Odaklan", "Focus Search Box")),
                                    ("F5", tr(lang, "İndirme Listesini Yenile", "Refresh Download List")),
                                    ("F1", tr(lang, "Bu Kısayol Penceresini Aç", "Open Shortcuts Help")),
                                    ("Space", tr(lang, "Seçili İndirmeyi Duraklat / Devam Et", "Pause / Resume Selected")),
                                    ("Delete", tr(lang, "Seçili Kaydı Listeden Kaldır", "Remove Selected from List")),
                                    ("Shift + Delete", tr(lang, "Seçili Kaydı Diskten ve Listeden Sil", "Delete Selected from Disk")),
                                    ("Esc", tr(lang, "Açık Pencereyi / Popup'ı Kapat", "Close Active Modal / Popup")),
                                ];
                                for (k, desc) in shortcuts {
                                    ui.label(RichText::new(k).strong().size(12.0).color(theme::ACCENT_CYAN));
                                    ui.label(RichText::new(desc).size(12.0).color(theme::TEXT_PRIMARY));
                                    ui.end_row();
                                }
                            });
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if widgets::primary_button(ui, tr(lang, "Kapat", "Close")).clicked() {
                                close_after = true;
                            }
                        });
                    });
                if !open || close_after {
                    self.modal = ActiveModal::None;
                }
            }
        }
    }
}

fn setting_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0f32, theme::BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(13.0).strong().color(theme::TEXT_PRIMARY));
            ui.add_space(4.0);
            add_contents(ui);
        });
}

fn telemetry_pill(
    ui: &mut egui::Ui,
    title: &str,
    value: &str,
    subtitle: &str,
    accent: Color32,
) {
    egui::Frame::new()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0f32, theme::BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(dot_r.center(), 3.5, accent);
                ui.label(RichText::new(title).size(10.0).strong().color(theme::TEXT_MUTED));
            });
            ui.label(RichText::new(value).size(16.0).strong().color(theme::TEXT_PRIMARY));
            ui.label(RichText::new(subtitle).size(10.5).color(theme::TEXT_SECONDARY));
        });
}

fn settings_rail_btn(
    ui: &mut egui::Ui,
    current: &mut SettingsTab,
    target: SettingsTab,
    label: &str,
) {
    let active = *current == target;
    let btn = egui::Button::new(
        RichText::new(label)
            .size(12.5)
            .strong()
            .color(if active { Color32::WHITE } else { theme::TEXT_SECONDARY }),
    )
    .min_size(Vec2::new(155.0, 34.0))
    .fill(if active { theme::ACCENT_BLUE } else { theme::BG_CARD })
    .stroke(Stroke::new(
        1.0f32,
        if active { theme::ACCENT_CYAN } else { theme::BORDER_SUBTLE },
    ))
    .corner_radius(CornerRadius::same(8));

    if ui.add(btn).clicked() {
        *current = target;
    }
    ui.add_space(4.0);
}

fn expand_sequential_pattern(candidate: &str) -> Vec<String> {
    if let (Some(lb), Some(rb)) = (candidate.find('['), candidate.find(']')) {
        if lb < rb {
            let inner = &candidate[lb + 1..rb];
            if let Some((a_str, b_str)) = inner.split_once('-') {
                if !a_str.is_empty()
                    && !b_str.is_empty()
                    && a_str.chars().all(|c| c.is_ascii_digit())
                    && b_str.chars().all(|c| c.is_ascii_digit())
                {
                    if let (Ok(a), Ok(b)) = (a_str.parse::<u32>(), b_str.parse::<u32>()) {
                        if a <= b && (b - a) < 500 {
                            let width = a_str.len();
                            let prefix = &candidate[..lb];
                            let suffix = &candidate[rb + 1..];
                            return (a..=b)
                                .map(|n| format!("{prefix}{n:0width$}{suffix}"))
                                .collect();
                        }
                    }
                }
            }
        }
    }
    vec![candidate.to_string()]
}

fn extract_http_urls(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut idx = 0;

    while let Some(rel) = text[idx..]
        .find("https://")
        .into_iter()
        .chain(text[idx..].find("http://"))
        .min()
    {
        let start = idx + rel;
        let rest = &text[start..];
        let end_rel = rest
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '"' | '\'' | '<' | '>' | '{' | '}' | '\\' | '`')
            })
            .unwrap_or(rest.len());
        let candidate = rest[..end_rel].trim_end_matches(|c: char| matches!(c, ',' | ';' | '.' | ')'));
        idx = start + end_rel.max(1);

        for expanded in expand_sequential_pattern(candidate) {
            if url::Url::parse(&expanded).is_ok() && seen.insert(expanded.clone()) {
                out.push(expanded);
            }
        }
    }
    out
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        s.to_string()
    } else {
        let mut out: String = chars[..max_chars - 1].iter().collect();
        out.push('…');
        out
    }
}

fn toolbar_divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 44.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.center().x, rect.min.y + 4.0), Pos2::new(rect.center().x, rect.max.y - 4.0)],
        Stroke::new(1.0f32, theme::BORDER),
    );
}

fn sidebar_section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(10.5)
            .strong()
            .color(theme::TEXT_MUTED),
    );
    ui.add_space(3.0);
}

fn nav_item(
    ui: &mut egui::Ui,
    current: &mut NavFilter,
    target: NavFilter,
    icon: NavIcon,
    label: &str,
    badge: Option<usize>,
) {
    let active = *current == target;
    let id = ui.make_persistent_id(("nav", label));

    let accent = match icon {
        NavIcon::All => theme::ACCENT_BLUE,
        NavIcon::Active => theme::ACCENT_CYAN,
        NavIcon::Completed => theme::SUCCESS,
        NavIcon::Paused => theme::WARNING,
        NavIcon::Failed => theme::DANGER,
        NavIcon::Archive => theme::PURPLE,
        NavIcon::Program => theme::ACCENT_BLUE,
        NavIcon::Video => theme::ACCENT_CYAN,
        NavIcon::Document => theme::WARNING,
    };

    let inner_resp = egui::Frame::new()
        .fill(if active {
            theme::BG_CARD_ELEVATED
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if active {
            Stroke::new(1.0f32, Color32::from_rgb(62, 62, 82))
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // 24x24 rounded colored icon badge
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36))
                    .stroke(Stroke::new(1.0f32, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 120)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(5))
                    .show(ui, |ui| {
                        widgets::draw_nav_icon(ui, icon, widgets::lerp_color(accent, Color32::WHITE, 0.25));
                    });

                ui.add_space(4.0);
                let text_col = if active {
                    theme::TEXT_PRIMARY
                } else {
                    Color32::from_rgb(208, 208, 222)
                };
                ui.label(RichText::new(label).size(12.5).strong().color(text_col));

                if let Some(n) = badge {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(theme::BG_INPUT)
                            .stroke(Stroke::new(1.0f32, if active { theme::ACCENT_BLUE } else { theme::BORDER }))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(n.to_string())
                                        .size(10.5)
                                        .strong()
                                        .color(if active { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY }),
                                );
                            });
                    });
                }
            });
        });

    let rect = inner_resp.response.rect;
    let resp = inner_resp.response.interact(Sense::click());
    let _hover_t = ui.ctx().animate_bool_responsive(id, resp.hovered());
    if active {
        let bar = Rect::from_min_size(
            Pos2::new(rect.min.x + 1.0, rect.min.y + 6.0),
            Vec2::new(3.5, (rect.height() - 12.0).max(8.0)),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), theme::ACCENT_CYAN);
    }

    if resp.clicked() {
        *current = target;
    }
}

fn worker_loop(cmd_rx: Receiver<WorkerCmd>, evt_tx: Sender<WorkerEvent>, ctx: egui::Context) {
    let _ = nova_ipc::ensure_agent_and_send(&IpcRequest::Ping);

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            WorkerCmd::Refresh => {
                match nova_ipc::send_request_blocking(&IpcRequest::ListDownloads) {
                    Ok(IpcResponse::Downloads {
                        items,
                        total_speed_bps,
                    }) => {
                        let _ = evt_tx.send(WorkerEvent::Downloads {
                            items,
                            total_speed: total_speed_bps,
                            connected: true,
                        });
                    }
                    _ => {
                        let _ = evt_tx.send(WorkerEvent::Downloads {
                            items: Vec::new(),
                            total_speed: 0.0,
                            connected: false,
                        });
                    }
                }
            }
            WorkerCmd::RefreshOne(id) => {
                match nova_ipc::send_request_blocking(&IpcRequest::GetDownload { id }) {
                    Ok(IpcResponse::Download { item }) => {
                        let _ = evt_tx.send(WorkerEvent::SingleDownload {
                            item,
                            connected: true,
                        });
                    }
                    _ => {
                        let _ = evt_tx.send(WorkerEvent::SingleDownload {
                            item: None,
                            connected: false,
                        });
                    }
                }
            }
            WorkerCmd::Send(req) => {
                match nova_ipc::ensure_agent_and_send(&req) {
                    Ok(IpcResponse::Settings { settings }) => {
                        let _ = evt_tx.send(WorkerEvent::Settings(settings));
                    }
                    Ok(IpcResponse::Enqueued { item }) => {
                        let _ = evt_tx.send(WorkerEvent::StatusToast(
                            format!("Eklendi: {}", item.file_name),
                            false,
                        ));
                        if let Ok(IpcResponse::Downloads {
                            items,
                            total_speed_bps,
                        }) = nova_ipc::send_request_blocking(&IpcRequest::ListDownloads)
                        {
                            let _ = evt_tx.send(WorkerEvent::Downloads {
                                items,
                                total_speed: total_speed_bps,
                                connected: true,
                            });
                        }
                    }
                    Ok(IpcResponse::BatchEnqueued { count }) => {
                        let _ = evt_tx.send(WorkerEvent::StatusToast(
                            format!("{count} indirme kuyruğa eklendi."),
                            false,
                        ));
                        if let Ok(IpcResponse::Downloads {
                            items,
                            total_speed_bps,
                        }) = nova_ipc::send_request_blocking(&IpcRequest::ListDownloads)
                        {
                            let _ = evt_tx.send(WorkerEvent::Downloads {
                                items,
                                total_speed: total_speed_bps,
                                connected: true,
                            });
                        }
                    }
                    Ok(IpcResponse::HashResult { id, sha256 }) => {
                        let _ = evt_tx.send(WorkerEvent::HashComputed { id, sha256 });
                    }
                    Ok(IpcResponse::Error { message }) => {
                        let _ = evt_tx.send(WorkerEvent::StatusToast(message, true));
                    }
                    Ok(IpcResponse::Ok { message }) => {
                        let _ = evt_tx.send(WorkerEvent::StatusToast(message, false));
                        if let Ok(IpcResponse::Downloads {
                            items,
                            total_speed_bps,
                        }) = nova_ipc::send_request_blocking(&IpcRequest::ListDownloads)
                        {
                            let _ = evt_tx.send(WorkerEvent::Downloads {
                                items,
                                total_speed: total_speed_bps,
                                connected: true,
                            });
                        }
                    }
                    Ok(_) => {
                        if let Ok(IpcResponse::Downloads {
                            items,
                            total_speed_bps,
                        }) = nova_ipc::send_request_blocking(&IpcRequest::ListDownloads)
                        {
                            let _ = evt_tx.send(WorkerEvent::Downloads {
                                items,
                                total_speed: total_speed_bps,
                                connected: true,
                            });
                        }
                    }
                    Err(e) => {
                        let _ = evt_tx.send(WorkerEvent::StatusToast(e, true));
                    }
                }
            }
            WorkerCmd::CheckUpdate { silent } => {
                let tx = evt_tx.clone();
                let ctx_c = ctx.clone();
                std::thread::spawn(move || {
                    match check_github_update() {
                        Ok(latest) => {
                            let _ = tx.send(WorkerEvent::UpdateChecked {
                                latest,
                                error: None,
                                silent,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::UpdateChecked {
                                latest: None,
                                error: Some(e),
                                silent,
                            });
                        }
                    }
                    ctx_c.request_repaint();
                });
            }
            WorkerCmd::InstallUpdate(url) => {
                let tx = evt_tx.clone();
                let ctx_c = ctx.clone();
                std::thread::spawn(move || {
                    match download_and_launch_setup(&url) {
                        Ok(()) => {
                            let _ = tx.send(WorkerEvent::UpdateReadyToRestart);
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::StatusToast(
                                format!("Güncelleme hatası: {e}"),
                                true,
                            ));
                        }
                    }
                    ctx_c.request_repaint();
                });
            }
            WorkerCmd::Collect(url) => {
                match nova_ipc::ensure_agent_and_send(&IpcRequest::CollectLinks { url }) {
                    Ok(IpcResponse::Collected {
                        links,
                        source_title,
                    }) => {
                        let _ = evt_tx.send(WorkerEvent::Collected {
                            links,
                            title: source_title,
                        });
                    }
                    Ok(IpcResponse::Error { message }) => {
                        let _ = evt_tx.send(WorkerEvent::CollectFailed(message));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(WorkerEvent::CollectFailed(e));
                    }
                    _ => {
                        let _ = evt_tx.send(WorkerEvent::CollectFailed(
                            "Beklenmeyen ajan yanıtı alındı.".into(),
                        ));
                    }
                }
            }
        }
        ctx.request_repaint();
    }
}

fn build_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: logo_rgba::LOGO_RGBA.to_vec(),
        width: logo_rgba::LOGO_SIZE as u32,
        height: logo_rgba::LOGO_SIZE as u32,
    }
}

struct DetailPopupApp {
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,
    target_id: String,
    auto_close: bool,
    item: Option<DownloadItem>,
    settings: AppSettings,
    speed_history: VecDeque<f64>,
    peak_speed_bps: f64,
    detail_tab: u8,
    detail_parts_open: bool,
    focus_frames: u8,
    pinned: bool,
    copied_at: Option<Instant>,
    copied_kind: &'static str,
    completed_at: Option<Instant>,
    opened_at: Instant,
    agent_connected: bool,
    last_poll: Instant,
    prev_title: String,
}

impl DetailPopupApp {
    fn new(cc: &eframe::CreationContext<'_>, target_id: String, auto_close: bool) -> Self {
        theme::apply_nova_theme(&cc.egui_ctx);
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let ctx_clone = cc.egui_ctx.clone();
        std::thread::spawn(move || worker_loop(cmd_rx, evt_tx, ctx_clone));
        let _ = cmd_tx.send(WorkerCmd::Send(IpcRequest::GetSettings));
        let _ = cmd_tx.send(WorkerCmd::RefreshOne(target_id.clone()));
        Self {
            cmd_tx,
            evt_rx,
            target_id,
            auto_close,
            item: None,
            settings: AppSettings::default(),
            speed_history: VecDeque::with_capacity(48),
            peak_speed_bps: 0.0,
            detail_tab: 0,
            detail_parts_open: true,
            focus_frames: 4,
            pinned: false,
            copied_at: None,
            copied_kind: "url",
            completed_at: None,
            opened_at: Instant::now(),
            agent_connected: true,
            last_poll: Instant::now(),
            prev_title: String::new(),
        }
    }
}

impl eframe::App for DetailPopupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::SingleDownload { item, connected } => {
                    self.agent_connected = connected;
                    if let Some(found) = item {
                        if found.speed_bps > self.peak_speed_bps {
                            self.peak_speed_bps = found.speed_bps;
                        }
                        if self.speed_history.len() >= 48 {
                            self.speed_history.pop_front();
                        }
                        self.speed_history.push_back(found.speed_bps);
                        if found.status == DownloadStatus::Completed && self.completed_at.is_none() {
                            self.completed_at = Some(Instant::now());
                        } else if found.status != DownloadStatus::Completed {
                            self.completed_at = None;
                        }
                        self.item = Some(found);
                    }
                }
                WorkerEvent::Settings(s) => {
                    self.settings = s;
                }
                _ => {}
            }
        }

        let poll_interval = match self.item.as_ref().map(|i| i.status) {
            Some(DownloadStatus::Downloading | DownloadStatus::Probing) => Duration::from_millis(250),
            Some(DownloadStatus::Queued | DownloadStatus::Paused) => Duration::from_millis(700),
            Some(DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Cancelled) => Duration::from_millis(1500),
            None => Duration::from_millis(350),
        };
        if self.last_poll.elapsed() >= poll_interval {
            self.last_poll = Instant::now();
            let _ = self.cmd_tx.send(WorkerCmd::RefreshOne(self.target_id.clone()));
        }
        ctx.request_repaint_after(poll_interval);

        if self.focus_frames > 0 {
            if self.focus_frames == 4 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                    560.0,
                    if self.detail_parts_open { 568.0 } else { 378.0 },
                )));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            force_center_on_primary_monitor("", ctx);
            self.focus_frames -= 1;
        }

        ctx.set_zoom_factor(self.settings.ui_scale.clamp(0.85, 1.35));
        let lang = self.settings.language;
        let auto_close_remaining: Option<u64> = None;

        if let Some(ref item) = self.item {
            if self.auto_close && matches!(item.status, DownloadStatus::Completed | DownloadStatus::Cancelled) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            let pct = (item.progress() * 100.0).round() as u32;
            let title = if item.status == DownloadStatus::Downloading && item.speed_bps > 1.0 {
                format!("{pct}% • {} - {}", format_speed(item.speed_bps), item.file_name)
            } else if item.status == DownloadStatus::Completed {
                format!("{} - {}", tr(lang, "Tamamlandı", "Done"), item.file_name)
            } else {
                format!("{pct}% - {}", item.file_name)
            };
            if title != self.prev_title {
                self.prev_title = title.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
            }
        }

        let prev_parts = self.detail_parts_open;
        let mut should_close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut action_pause = false;
        let mut action_resume = false;
        let mut action_stop = false;
        let speed_samples: Vec<f64> = self.speed_history.iter().copied().collect();
        let item_opt = self.item.clone();

        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                if let Some(ref item) = item_opt {
                    if matches!(item.status, DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued) {
                        action_pause = true;
                    } else if matches!(item.status, DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled) {
                        action_resume = true;
                    }
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::O)) {
                if let Some(ref item) = item_opt {
                    open::that(&item.destination_dir);
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::C)) {
                if let Some(ref item) = item_opt {
                    ctx.copy_text(item.url.clone());
                    self.copied_at = Some(Instant::now());
                    self.copied_kind = "url";
                }
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_CANVAS)
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                if let Some(ref item) = item_opt {
                    let (badge_txt, badge_col) = match item.status {
                        DownloadStatus::Downloading | DownloadStatus::Probing => (tr(lang, "Aktif", "Active"), theme::ACCENT_CYAN),
                        DownloadStatus::Queued => (tr(lang, "Sırada", "Queued"), theme::TEXT_SECONDARY),
                        DownloadStatus::Paused => (tr(lang, "Duraklatıldı", "Paused"), theme::WARNING),
                        DownloadStatus::Completed => (tr(lang, "Tamamlandı", "Completed"), theme::SUCCESS),
                        DownloadStatus::Failed => (tr(lang, "Hata", "Failed"), theme::DANGER),
                        DownloadStatus::Cancelled => (tr(lang, "İptal", "Cancelled"), theme::TEXT_MUTED),
                    };

                    ui.horizontal(|ui| {
                        if widgets::segmented_tab_pill(ui, tr(lang, "Bilgi", "Info"), self.detail_tab == 0).clicked() {
                            self.detail_tab = 0;
                        }
                        if widgets::segmented_tab_pill(ui, tr(lang, "Bağlantı & Konum", "URL & Path"), self.detail_tab == 1).clicked() {
                            self.detail_tab = 1;
                        }
                        ui.add_space(4.0);
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(badge_col.r(), badge_col.g(), badge_col.b(), 30))
                            .stroke(Stroke::new(1.0f32, badge_col))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(badge_txt).size(10.5).strong().color(badge_col));
                            });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let pin_lbl = if self.pinned {
                                tr(lang, "Sabit", "Pinned")
                            } else {
                                tr(lang, "Sabitle", "Pin")
                            };
                            let pin_btn = egui::Button::new(
                                RichText::new(pin_lbl)
                                    .size(11.0)
                                    .color(if self.pinned { theme::ACCENT_CYAN } else { theme::TEXT_SECONDARY }),
                            )
                            .fill(if self.pinned { theme::BG_CARD_ELEVATED } else { theme::BG_CARD })
                            .stroke(Stroke::new(1.0f32, if self.pinned { theme::ACCENT_CYAN } else { theme::BORDER }))
                            .corner_radius(CornerRadius::same(6));
                            if ui.add(pin_btn).clicked() {
                                self.pinned = !self.pinned;
                                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if self.pinned {
                                    egui::WindowLevel::AlwaysOnTop
                                } else {
                                    egui::WindowLevel::Normal
                                }));
                            }
                            ui.checkbox(
                                &mut self.auto_close,
                                RichText::new(tr(lang, "Bitince Kapat", "Auto-close")).size(11.0).color(theme::TEXT_SECONDARY),
                            );
                        });
                    });
                    ui.add_space(8.0);

                    if item.status == DownloadStatus::Completed {
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(theme::SUCCESS.r(), theme::SUCCESS.g(), theme::SUCCESS.b(), 26))
                            .stroke(Stroke::new(1.0f32, theme::SUCCESS))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let done_msg = match auto_close_remaining {
                                        Some(s) => match lang {
                                            AppLang::Tr => format!("İndirme tamamlandı • {s} sn içinde kapanacak"),
                                            AppLang::En => format!("Download complete • Closing in {s}s"),
                                        },
                                        None => tr(lang, "İndirme tamamlandı — dosya kullanıma hazır", "Download complete — ready to open").to_string(),
                                    };
                                    ui.label(RichText::new(done_msg).size(11.5).strong().color(theme::SUCCESS));
                                });
                            });
                        ui.add_space(8.0);
                    }

                    egui::Frame::new()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0f32, theme::BORDER))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if self.detail_tab == 0 {
                                let status_str = item.status.label(lang);
                                let eta_str = format_eta_lang(item.eta_seconds, lang);
                                let size_str = item.total_bytes.map(format_bytes).unwrap_or_else(|| "—".to_string());
                                let rem_part = item
                                    .total_bytes
                                    .map(|t| format!(" • {}: {}", tr(lang, "Kalan", "Left"), format_bytes(t.saturating_sub(item.downloaded_bytes))))
                                    .unwrap_or_default();
                                let dl_str = format!("{} ({:.1}%){}", format_bytes(item.downloaded_bytes), item.progress() * 100.0, rem_part);
                                let elapsed_secs = (chrono::Utc::now() - item.created_at).num_seconds().max(1) as f64;
                                let avg_speed = if item.downloaded_bytes > 0 {
                                    item.downloaded_bytes as f64 / elapsed_secs
                                } else {
                                    0.0
                                };
                                let speed_line = if item.status == DownloadStatus::Completed {
                                    if self.peak_speed_bps > 1.0 {
                                        format!(
                                            "{}: {} • {}: {}",
                                            tr(lang, "Ort", "Avg"),
                                            format_speed(avg_speed),
                                            tr(lang, "Tepe", "Peak"),
                                            format_speed(self.peak_speed_bps)
                                        )
                                    } else {
                                        format!("{}: {}", tr(lang, "Ort", "Avg"), format_speed(avg_speed))
                                    }
                                } else {
                                    let cur = if item.speed_bps > 1.0 { format_speed(item.speed_bps) } else { "0 B/s".to_string() };
                                    if self.peak_speed_bps > 1.0 {
                                        format!(
                                            "{cur}  ({}: {} • {}: {})",
                                            tr(lang, "Tepe", "Peak"),
                                            format_speed(self.peak_speed_bps),
                                            tr(lang, "Ort", "Avg"),
                                            format_speed(avg_speed)
                                        )
                                    } else {
                                        cur
                                    }
                                };

                                egui::Grid::new("standalone_detail_info_grid")
                                    .num_columns(2)
                                    .spacing([22.0, 5.5])
                                    .show(ui, |ui| {
                                        let rows = [
                                            (tr(lang, "Ad:", "Name:"), item.file_name.clone(), theme::TEXT_PRIMARY),
                                            (tr(lang, "Kaynak:", "Host:"), item.source_host.clone(), theme::TEXT_SECONDARY),
                                            (tr(lang, "Durum:", "Status:"), status_str.to_string(), badge_col),
                                            (tr(lang, "Boyut:", "Size:"), size_str, theme::TEXT_PRIMARY),
                                            (tr(lang, "İndirilen:", "Downloaded:"), dl_str, theme::TEXT_PRIMARY),
                                            (tr(lang, "Hız:", "Speed:"), speed_line, theme::ACCENT_CYAN),
                                            (tr(lang, "Bağlantılar:", "Connections:"), format!("{}x", item.connections), theme::TEXT_PRIMARY),
                                            (tr(lang, "Kalan Süre:", "Remaining Time:"), eta_str, theme::TEXT_PRIMARY),
                                            (
                                                tr(lang, "Devam Desteği:", "Resume Support:"),
                                                if item.supports_ranges {
                                                    tr(lang, "Evet", "Yes").to_string()
                                                } else {
                                                    tr(lang, "Hayır", "No").to_string()
                                                },
                                                if item.supports_ranges { theme::SUCCESS } else { theme::WARNING },
                                            ),
                                        ];
                                        for (k, v, col) in rows {
                                            ui.label(RichText::new(k).size(12.0).color(theme::TEXT_MUTED));
                                            ui.add(egui::Label::new(RichText::new(v).size(12.0).color(col)).wrap());
                                            ui.end_row();
                                        }
                                    });
                                if item.status == DownloadStatus::Failed {
                                    if let Some(ref err) = item.error_message {
                                        if !err.trim().is_empty() {
                                            ui.add_space(6.0);
                                            egui::Frame::new()
                                                .fill(Color32::from_rgba_unmultiplied(theme::DANGER.r(), theme::DANGER.g(), theme::DANGER.b(), 28))
                                                .stroke(Stroke::new(1.0f32, theme::DANGER))
                                                .corner_radius(CornerRadius::same(6))
                                                .inner_margin(Margin::symmetric(8, 5))
                                                .show(ui, |ui| {
                                                    ui.add(egui::Label::new(RichText::new(format!("Hata: {err}")).size(11.5).color(theme::DANGER)).wrap());
                                                });
                                        }
                                    }
                                }
                                ui.add_space(6.0);
                                if speed_samples.len() >= 2 && (item.status != DownloadStatus::Completed || self.peak_speed_bps > 1.0) {
                                    widgets::draw_sparkline(ui, &speed_samples, 38.0);
                                }
                            } else {
                                ui.label(RichText::new(tr(lang, "Bağlantı Adresi:", "URL:")).size(11.5).color(theme::TEXT_MUTED));
                                ui.horizontal(|ui| {
                                    let mut u = item.url.clone();
                                    ui.add(egui::TextEdit::singleline(&mut u).desired_width((ui.available_width() - 96.0).max(200.0)));
                                    if ui.button(tr(lang, "Kopyala", "Copy")).clicked() {
                                        ui.ctx().copy_text(item.url.clone());
                                        self.copied_at = Some(Instant::now());
                                        self.copied_kind = "url";
                                    }
                                });
                                ui.add_space(8.0);
                                ui.label(RichText::new(tr(lang, "Tam Dosya Yolu:", "Full File Path:")).size(11.5).color(theme::TEXT_MUTED));
                                let full_path = std::path::Path::new(&item.destination_dir)
                                    .join(&item.file_name)
                                    .to_string_lossy()
                                    .to_string();
                                ui.horizontal(|ui| {
                                    let mut fp = full_path.clone();
                                    ui.add(egui::TextEdit::singleline(&mut fp).desired_width((ui.available_width() - 180.0).max(160.0)));
                                    if ui.small_button(tr(lang, "Yolu Kopyala", "Copy Path")).clicked() {
                                        ui.ctx().copy_text(full_path);
                                        self.copied_at = Some(Instant::now());
                                        self.copied_kind = "path";
                                    }
                                    if ui.small_button(tr(lang, "Klasörü Aç", "Open Folder")).clicked() {
                                        open::that(&item.destination_dir);
                                    }
                                });
                                if let Some(t) = self.copied_at {
                                    if t.elapsed().as_secs_f32() < 2.5 {
                                        let copied_msg = if self.copied_kind == "path" {
                                            tr(lang, "Dosya yolu panoya kopyalandı", "File path copied to clipboard")
                                        } else {
                                            tr(lang, "Bağlantı adresi panoya kopyalandı", "URL copied to clipboard")
                                        };
                                        ui.add_space(4.0);
                                        ui.label(RichText::new(copied_msg).size(11.0).color(theme::SUCCESS));
                                    }
                                }
                                ui.add_space(8.0);
                                if speed_samples.len() >= 2 {
                                    widgets::draw_sparkline(ui, &speed_samples, 56.0);
                                }
                            }
                        });

                    ui.add_space(10.0);
                    let prog_col = match item.status {
                        DownloadStatus::Paused => Some(theme::WARNING),
                        DownloadStatus::Failed => Some(theme::DANGER),
                        DownloadStatus::Completed => Some(theme::SUCCESS),
                        _ => None,
                    };
                    ui.horizontal(|ui| {
                        let pct_str = format!("{:.1}%", item.progress() * 100.0);
                        ui.add_sized([(ui.available_width() - 54.0).max(160.0), 12.0], |ui: &mut egui::Ui| {
                            widgets::draw_progress_bar(ui, item.progress(), 10.0, prog_col);
                            ui.response()
                        });
                        ui.label(RichText::new(pct_str).size(12.0).strong().color(theme::TEXT_PRIMARY));
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let arrow = if self.detail_parts_open { "^" } else { "v" };
                        if ui.button(format!("{arrow} {}", tr(lang, "Parça Bilgisi", "Part Info"))).clicked() {
                            self.detail_parts_open = !self.detail_parts_open;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let close_lbl = match auto_close_remaining {
                                Some(s) => format!("{} ({s}s)", tr(lang, "Kapat", "Close")),
                                _ => tr(lang, "Kapat", "Close").to_string(),
                            };
                            if ui.button(close_lbl).clicked() {
                                should_close = true;
                            }
                            if matches!(item.status, DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued | DownloadStatus::Paused) {
                                if ui.button(tr(lang, "Durdur", "Stop")).clicked() {
                                    action_stop = true;
                                }
                            }
                            if item.status == DownloadStatus::Completed {
                                if ui.button(tr(lang, "Klasörü Aç", "Open Folder")).clicked() {
                                    open::that(&item.destination_dir);
                                }
                                if ui.button(tr(lang, "Aç", "Open")).clicked() {
                                    let full = std::path::Path::new(&item.destination_dir).join(&item.file_name);
                                    open::that(full);
                                }
                            } else if item.status == DownloadStatus::Downloading || item.status == DownloadStatus::Probing || item.status == DownloadStatus::Queued {
                                if ui.button(tr(lang, "Duraklat", "Pause")).clicked() {
                                    action_pause = true;
                                }
                            } else if item.status == DownloadStatus::Paused || item.status == DownloadStatus::Failed || item.status == DownloadStatus::Cancelled {
                                let res_lbl = if item.status == DownloadStatus::Failed {
                                    tr(lang, "Tekrar Dene", "Retry")
                                } else {
                                    tr(lang, "Devam Et", "Resume")
                                };
                                if ui.button(res_lbl).clicked() {
                                    action_resume = true;
                                }
                            }
                        });
                    });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "Boşluk: Duraklat/Devam • Ctrl+O: Klasör • Ctrl+C: URL • Esc: Kapat",
                            "Space: Pause/Resume • Ctrl+O: Folder • Ctrl+C: URL • Esc: Close",
                        ))
                        .size(10.0)
                        .color(theme::TEXT_MUTED),
                    );

                    if self.detail_parts_open {
                        ui.add_space(6.0);
                        let active_segs = item.segments.iter().filter(|s| s.state == SegmentState::Active).count();
                        let done_segs = item.segments.iter().filter(|s| s.state == SegmentState::Completed).count();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}  •  {}: {} / {}",
                                    tr(lang, "Aktif Parça", "Active"),
                                    active_segs,
                                    tr(lang, "Tamamlanan", "Done"),
                                    done_segs,
                                    item.segments.len()
                                ))
                                .size(11.0)
                                .color(theme::TEXT_SECONDARY),
                            );
                        });
                        ui.add_space(3.0);
                        widgets::draw_mini_segments(ui, &item.segments);
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0f32, theme::BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                let scroll_h = ui.available_height().max(110.0);
                                egui::ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                                    egui::Grid::new("standalone_detail_parts_table")
                                        .num_columns(6)
                                        .spacing([12.0, 4.0])
                                        .show(ui, |ui| {
                                            ui.label(RichText::new("#").size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.label(RichText::new(tr(lang, "Durum", "Status")).size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.label(RichText::new(tr(lang, "Hız", "Speed")).size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.label(RichText::new(tr(lang, "İndirilen", "Downloaded")).size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.label(RichText::new(tr(lang, "Toplam", "Total")).size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.label(RichText::new(tr(lang, "İlerleme", "Progress")).size(11.5).strong().color(theme::TEXT_MUTED));
                                            ui.end_row();

                                            for seg in &item.segments {
                                                let (st_txt, st_col) = match seg.state {
                                                    SegmentState::Completed => (tr(lang, "Tamamlandı", "Completed"), theme::SUCCESS),
                                                    SegmentState::Active => (tr(lang, "Veri Alınıyor", "Receiving Data"), theme::TEXT_PRIMARY),
                                                    SegmentState::Failed => (tr(lang, "Hata", "Failed"), theme::DANGER),
                                                    SegmentState::Pending => (tr(lang, "Bekliyor", "Pending"), theme::TEXT_MUTED),
                                                };
                                                let total_seg = if seg.end >= seg.start { seg.end - seg.start + 1 } else { 0 };
                                                let seg_pct = if total_seg > 0 {
                                                    (seg.downloaded as f32 / total_seg as f32).clamp(0.0, 1.0)
                                                } else if seg.state == SegmentState::Completed {
                                                    1.0
                                                } else {
                                                    0.0
                                                };
                                                let spd_col = if seg.speed_bps > 1.0 { theme::ACCENT_CYAN } else { theme::TEXT_MUTED };
                                                ui.label(RichText::new(format!("{}", seg.index + 1)).size(11.5).color(theme::TEXT_SECONDARY));
                                                ui.label(RichText::new(st_txt).size(11.5).color(st_col));
                                                ui.label(RichText::new(format_speed(seg.speed_bps)).size(11.5).color(spd_col));
                                                ui.label(RichText::new(format_bytes(seg.downloaded)).size(11.5).color(theme::TEXT_PRIMARY));
                                                ui.label(RichText::new(format_bytes(total_seg)).size(11.5).color(theme::TEXT_SECONDARY));
                                                ui.add_sized([80.0, 8.0], |ui: &mut egui::Ui| {
                                                    widgets::draw_progress_bar(ui, seg_pct, 6.0, Some(st_col));
                                                    ui.response()
                                                });
                                                ui.end_row();
                                            }
                                        });
                                });
                            });
                    }
                } else if self.opened_at.elapsed() >= Duration::from_secs(3) {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        let msg = if !self.agent_connected {
                            tr(lang, "NOVA Agent bağlantısı kurulamadı.", "Could not connect to NOVA Agent.")
                        } else {
                            tr(lang, "İndirme kaydı bulunamadı veya silinmiş.", "Download entry not found or removed.")
                        };
                        ui.label(RichText::new(msg).size(13.0).color(theme::WARNING));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "Yeniden Dene", "Retry")).clicked() {
                                self.opened_at = Instant::now();
                                let _ = self.cmd_tx.send(WorkerCmd::RefreshOne(self.target_id.clone()));
                            }
                            if ui.button(tr(lang, "Kapat", "Close")).clicked() {
                                should_close = true;
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr(lang, "Bağlanıyor...", "Connecting..."));
                    });
                }
            });

        if self.detail_parts_open != prev_parts {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                560.0,
                if self.detail_parts_open { 568.0 } else { 378.0 },
            )));
        }
        if action_pause {
            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Pause { id: self.target_id.clone() }));
        }
        if action_resume {
            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Resume { id: self.target_id.clone() }));
        }
        if action_stop {
            let _ = self.cmd_tx.send(WorkerCmd::Send(IpcRequest::Cancel { id: self.target_id.clone() }));
            should_close = true;
        }
        if should_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[cfg(windows)]
fn primary_monitor_centered_pos(win_w: f32, win_h: f32, cascade_idx: u32) -> Option<egui::Pos2> {
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut Rect,
            f_win_ini: u32,
        ) -> i32;
    }
    const SPI_GETWORKAREA: u32 = 0x0030;
    let mut area = Rect::default();
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area, 0) };
    if ok == 0 {
        return None;
    }
    let area_w = (area.right - area.left) as f32;
    let area_h = (area.bottom - area.top) as f32;
    let offset = (cascade_idx % 5) as f32 * 28.0;
    let x = area.left as f32 + ((area_w - win_w) * 0.5).max(16.0) + offset;
    let y = area.top as f32 + ((area_h - win_h) * 0.5).max(16.0) + offset;
    let max_x = (area.right as f32 - win_w).max(area.left as f32);
    let max_y = (area.bottom as f32 - win_h).max(area.top as f32);
    Some(egui::Pos2::new(
        x.clamp(area.left as f32, max_x),
        y.clamp(area.top as f32, max_y),
    ))
}

#[cfg(not(windows))]
fn primary_monitor_centered_pos(_win_w: f32, _win_h: f32, _cascade_idx: u32) -> Option<egui::Pos2> {
    None
}

#[cfg(windows)]
fn force_center_on_primary_monitor(_title: &str, _ctx: &egui::Context) -> bool {
    #[repr(C)]
    #[derive(Default, Copy, Clone)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }
    struct EnumCtx {
        target_pid: u32,
        found_hwnd: *mut std::ffi::c_void,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(*mut std::ffi::c_void, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, lpdw_process_id: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
        fn IsZoomed(hwnd: *mut std::ffi::c_void) -> i32;
        fn ShowWindow(hwnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
        fn GetWindowRect(hwnd: *mut std::ffi::c_void, lp_rect: *mut Rect) -> i32;
        fn MonitorFromPoint(pt: Point, dw_flags: u32) -> *mut std::ffi::c_void;
        fn GetMonitorInfoW(hmonitor: *mut std::ffi::c_void, lpmi: *mut MonitorInfo) -> i32;
        fn SetWindowPos(
            hwnd: *mut std::ffi::c_void,
            hwnd_insert_after: *mut std::ffi::c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }
    unsafe extern "system" fn enum_proc(hwnd: *mut std::ffi::c_void, l_param: isize) -> i32 {
        let ctx = &mut *(l_param as *mut EnumCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.target_pid && IsWindowVisible(hwnd) != 0 {
            let mut wr = Rect::default();
            if GetWindowRect(hwnd, &mut wr) != 0 && (wr.right - wr.left) >= 200 && (wr.bottom - wr.top) >= 150 {
                ctx.found_hwnd = hwnd;
                return 0;
            }
        }
        1
    }
    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_SHOWWINDOW: u32 = 0x0040;

    unsafe {
        let hmon = MonitorFromPoint(Point { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_null() {
            return false;
        }
        let mut mi = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect::default(),
            rc_work: Rect::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return false;
        }
        let area = mi.rc_work;
        let area_w = (area.right - area.left).max(400);
        let area_h = (area.bottom - area.top).max(300);

        let mut ectx = EnumCtx {
            target_pid: GetCurrentProcessId(),
            found_hwnd: std::ptr::null_mut(),
        };
        EnumWindows(enum_proc, &mut ectx as *mut EnumCtx as isize);
        if ectx.found_hwnd.is_null() {
            return false;
        }
        const SW_RESTORE: i32 = 9;
        const SWP_FRAMECHANGED: u32 = 0x0020;
        if IsZoomed(ectx.found_hwnd) != 0 {
            ShowWindow(ectx.found_hwnd, SW_RESTORE);
        }
        let mut wr = Rect::default();
        if GetWindowRect(ectx.found_hwnd, &mut wr) == 0 {
            return false;
        }
        let cur_w = (wr.right - wr.left).max(200);
        let cur_h = (wr.bottom - wr.top).max(150);
        let win_w = cur_w.min(area_w - 32);
        let win_h = cur_h.min(area_h - 32);
        let x = area.left + (area_w - win_w) / 2;
        let y = area.top + (area_h - win_h) / 2;
        let ok = SetWindowPos(
            ectx.found_hwnd,
            std::ptr::null_mut(),
            x,
            y,
            win_w,
            win_h,
            SWP_NOZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        ) != 0;
        let mut check = Rect::default();
        if GetWindowRect(ectx.found_hwnd, &mut check) != 0 {
            let cx = (check.left + check.right) / 2;
            let cy = (check.top + check.bottom) / 2;
            ok && cx >= area.left && cx <= area.right && cy >= area.top && cy <= area.bottom
        } else {
            ok
        }
    }
}

#[cfg(not(windows))]
fn force_center_on_primary_monitor(_title: &str, _ctx: &egui::Context) -> bool {
    true
}

#[cfg(windows)]
fn acquire_main_single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const std::ffi::c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut std::ffi::c_void;
    }
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> *mut std::ffi::c_void;
        fn ShowWindow(hwnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut std::ffi::c_void) -> i32;
    }
    const SW_RESTORE: i32 = 9;
    let mutex_name: Vec<u16> = r"Local\NOVA_MAIN_WINDOW_SINGLE_INSTANCE"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _handle = CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let title: Vec<u16> = "NOVA Download Manager"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            return false;
        }
    }
    true
}

#[cfg(not(windows))]
fn acquire_main_single_instance() -> bool {
    true
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--detail") {
        if let Some(target_id) = args.get(pos + 1).cloned() {
            let auto_close = args.iter().any(|a| a == "--auto");
            #[cfg(windows)]
            {
                use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
                #[link(name = "kernel32")]
                extern "system" {
                    fn CreateMutexW(
                        lp_mutex_attributes: *const std::ffi::c_void,
                        b_initial_owner: i32,
                        lp_name: *const u16,
                    ) -> *mut std::ffi::c_void;
                }
                let safe_id: String = target_id
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect();
                let mutex_name: Vec<u16> = format!("Local\\NOVA_DETAIL_POPUP_{safe_id}")
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                unsafe {
                    let _handle = CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr());
                    if GetLastError() == ERROR_ALREADY_EXISTS {
                        return Ok(());
                    }
                }
            }
            let cascade_idx: u32 = target_id
                .bytes()
                .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
            let mut viewport = egui::ViewportBuilder::default()
                .with_title("NOVA İndirme")
                .with_inner_size([560.0, 560.0])
                .with_min_inner_size([460.0, 320.0])
                .with_max_inner_size([860.0, 760.0])
                .with_maximized(false)
                .with_maximize_button(false)
                .with_resizable(true)
                .with_active(true)
                .with_icon(build_window_icon());
            let _ = cascade_idx;
            viewport = viewport.with_position([40.0, 40.0]);
            let options = eframe::NativeOptions {
                viewport,
                persist_window: false,
                ..Default::default()
            };
            return eframe::run_native(
                "NOVA İndirme",
                options,
                Box::new(move |cc| Ok(Box::new(DetailPopupApp::new(cc, target_id, auto_close)))),
            );
        }
    }

    if !acquire_main_single_instance() {
        return Ok(());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NOVA Download Manager")
        .with_inner_size([1280.0, 780.0])
        .with_min_inner_size([980.0, 620.0])
        .with_maximized(false)
        .with_icon(build_window_icon());
    viewport = viewport.with_position([40.0, 40.0]);

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "NOVA Download Manager",
        options,
        Box::new(|cc| Ok(Box::new(NovaApp::new(cc)))),
    )
}

fn tr<'a>(lang: AppLang, tr_text: &'a str, en_text: &'a str) -> &'a str {
    match lang {
        AppLang::Tr => tr_text,
        AppLang::En => en_text,
    }
}

fn play_completion_sound() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBeep(u_type: u32) -> i32;
        }
        let _ = MessageBeep(0x00000040);
    }
}

fn current_app_tag() -> &'static str {
    concat!("v", env!("CARGO_PKG_VERSION"))
}

fn parse_semver_tuple(tag: &str) -> (u64, u64, u64) {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn check_github_update() -> Result<Option<(String, String)>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent("NOVA-Download-Manager-Updater")
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get("https://api.github.com/repos/rea2721k/NOVA-Download-Manager-Rust/releases/latest")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("GitHub API HTTP {}", resp.status()));
        }
        let body = resp.text().await.map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let tag = json["tag_name"].as_str().unwrap_or("").to_string();
        if tag.is_empty() {
            return Ok(None);
        }
        if parse_semver_tuple(&tag) <= parse_semver_tuple(current_app_tag()) {
            return Ok(None);
        }
        let assets = json["assets"].as_array().cloned().unwrap_or_default();
        let setup_url = assets
            .iter()
            .find(|a| a["name"].as_str() == Some("NOVA-Download-Manager-Setup.exe"))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(|s| s.to_string());
        Ok(setup_url.map(|u| (tag, u)))
    })
}

fn download_and_launch_setup(url: &str) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let bytes = rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent("NOVA-Download-Manager-Updater")
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("İndirme hatası HTTP {}", resp.status()));
        }
        resp.bytes().await.map_err(|e| e.to_string())
    })?;

    let setup_path = std::env::temp_dir().join("NOVA-Download-Manager-Setup.exe");
    std::fs::write(&setup_path, &bytes).map_err(|e| e.to_string())?;
    std::process::Command::new(&setup_path)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
