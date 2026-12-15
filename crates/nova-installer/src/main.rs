#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nova_core::{
    install_dir, APP_NAME, CHROMIUM_EXTENSION_ID, FIREFOX_EXTENSION_ID, NATIVE_HOST_NAME,
};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

static PAYLOAD_ZIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CHROME_STORE_EXTENSION_ID: &str = "dlnkjcedhenbplnmepgbegdgjoefkcmj";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
fn msg_box(title: &str, text: &str, flags: u32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW;
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let m: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), flags) }
}

#[cfg(not(windows))]
fn msg_box(_title: &str, _text: &str, _flags: u32) -> i32 {
    6
}

struct BrowserInfo {
    name: &'static str,
    ext_subdir: &'static str,
    ext_url: &'static str,
}

fn detect_default_browser() -> BrowserInfo {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        ) {
            if let Ok(prog_id) = key.get_value::<String, _>("ProgId") {
                let lower = prog_id.to_ascii_lowercase();
                if lower.contains("edge") {
                    return BrowserInfo {
                        name: "Microsoft Edge",
                        ext_subdir: "chromium",
                        ext_url: "edge://extensions",
                    };
                } else if lower.contains("brave") {
                    return BrowserInfo {
                        name: "Brave",
                        ext_subdir: "chromium",
                        ext_url: "brave://extensions",
                    };
                } else if lower.contains("firefox") {
                    return BrowserInfo {
                        name: "Mozilla Firefox",
                        ext_subdir: "firefox",
                        ext_url: "about:debugging#/runtime/this-firefox",
                    };
                } else if lower.contains("chrome") {
                    return BrowserInfo {
                        name: "Google Chrome",
                        ext_subdir: "chromium",
                        ext_url: "chrome://extensions",
                    };
                }
            }
        }
    }

    BrowserInfo {
        name: "Google Chrome",
        ext_subdir: "chromium",
        ext_url: "chrome://extensions",
    }
}

fn copy_to_clipboard(text: &str) {
    let mut cmd = Command::new("clip");
    cmd.stdin(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Ok(mut child) = cmd.spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

fn prompt_and_setup_extension(dir: &Path) {
    let browser = detect_default_browser();
    if browser.ext_subdir == "chromium" {
        let store_url = format!(
            "https://chromewebstore.google.com/detail/{CHROME_STORE_EXTENSION_ID}"
        );
        let prompt = format!(
            "Varsayılan tarayıcınız ({}) algılandı.\n\nNOVA Tarayıcı Eklentisi Chrome Web Mağazası üzerinden açılsın mı?",
            browser.name
        );
        if msg_box(APP_NAME, &prompt, 0x04 | 0x20) == 6 {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "start", "", &store_url]);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.spawn();
        }
        return;
    }

    let prompt = format!(
        "Varsayılan tarayıcınız ({}) algılandı.\n\nNOVA Tarayıcı Eklentisi şimdi kurulsun mu?",
        browser.name
    );
    // MB_YESNO (0x04) | MB_ICONQUESTION (0x20)
    if msg_box(APP_NAME, &prompt, 0x04 | 0x20) != 6 {
        return;
    }

    let ext_path = dir.join("extensions").join(browser.ext_subdir);
    let ext_str = ext_path.to_string_lossy().into_owned();
    copy_to_clipboard(browser.ext_url);

    let mut cmd = Command::new("explorer.exe");
    cmd.arg(&ext_str);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.spawn();

    let hint = format!(
        "{} adresi panoya kopyalandı ve eklenti klasörü açıldı:\n{}\n\nTarayıcı adres çubuğuna Ctrl+V ile yapıştırıp eklenti klasörünü seçin.",
        browser.ext_url, ext_str
    );
    msg_box(APP_NAME, &hint, 0x40);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "--silent");
    let uninstall = args.iter().any(|a| a == "--uninstall");
    let wipe_all = args.iter().any(|a| a == "--wipe-all") || uninstall;

    if uninstall {
        if !silent {
            let res = msg_box(
                APP_NAME,
                "NOVA Download Manager sistemden tamamen kaldırılsın mı?",
                0x04 | 0x20,
            );
            if res != 6 {
                return;
            }
        }
        let dir = install_dir();
        if let Err(e) = run_uninstall(wipe_all) {
            if !silent {
                msg_box(APP_NAME, &format!("Kaldırma hatası: {e}"), 0x10);
            }
        } else {
            if !silent {
                msg_box(
                    APP_NAME,
                    "NOVA Download Manager başarıyla kaldırıldı.",
                    0x40,
                );
            }
            if wipe_all {
                schedule_dir_cleanup(&dir);
            }
        }
        return;
    }

    let dir = install_dir();
    let chrome_prefs = std::env::var("LOCALAPPDATA")
        .ok()
        .map(|l| PathBuf::from(l).join(r"Google\Chrome\User Data\Default\Preferences"));
    let ext_already_in_chrome = chrome_prefs
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|txt| txt.contains(CHROMIUM_EXTENSION_ID) || txt.contains(CHROME_STORE_EXTENSION_ID))
        .unwrap_or(false);
    if !silent && is_installed(&dir) {
        let choice = msg_box(
            APP_NAME,
            "NOVA Download Manager zaten kurulu.\n\nEvet: Güncelle / Yeniden Kur\nHayır: Programı Kaldır\nİptal: Çık",
            0x03 | 0x20,
        );
        match choice {
            6 => {}
            7 => {
                let _ = run_uninstall(true);
                msg_box(APP_NAME, "NOVA Download Manager kaldırıldı.", 0x40);
                schedule_dir_cleanup(&dir);
                return;
            }
            _ => return,
        }
    }

    if let Err(e) = run_install(&dir) {
        if !silent {
            msg_box(APP_NAME, &format!("Kurulum hatası: {e}"), 0x10);
        }
        return;
    }

    if !silent {
        if !ext_already_in_chrome {
            prompt_and_setup_extension(&dir);
        }
    }
}

fn kill_running_processes() {
    for proc_name in ["nova.exe", "nova-agent.exe", "nova-bridge.exe"] {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/F", "/IM", proc_name]);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    }
    std::thread::sleep(std::time::Duration::from_millis(350));
}

fn run_install(dir: &Path) -> Result<(), String> {
    if PAYLOAD_ZIP.len() < 128 {
        return Err("Kurulum paketi (payload.zip) boş. Önce Build-Release.cmd çalıştırılmalıdır.".into());
    }

    kill_running_processes();
    fs::create_dir_all(dir).map_err(|e| format!("Klasör oluşturulamadı: {e}"))?;

    let cursor = Cursor::new(PAYLOAD_ZIP);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|e| format!("Arşiv hatası: {e}"))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel_path) = file.enclosed_name() else {
            continue;
        };
        let out_path = dir.join(rel_path);
        if file.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out_file = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut file, &mut out_file).map_err(|e| e.to_string())?;
        }
    }

    if let Ok(self_exe) = std::env::current_exe() {
        let target_uninstaller = dir.join("nova-installer.exe");
        if self_exe != target_uninstaller {
            let _ = fs::copy(&self_exe, &target_uninstaller);
        }
    }

    register_native_messaging(dir)?;
    register_windows_integration(dir)?;
    create_start_menu_shortcuts(dir);

    let agent_exe = dir.join("nova-agent.exe");
    if agent_exe.exists() {
        let mut cmd = Command::new(&agent_exe);
        cmd.arg("--background");
        #[cfg(windows)]
        cmd.creation_flags(0x00000008 | CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }

    let ui_exe = dir.join("nova.exe");
    if ui_exe.exists() {
        let mut cmd = Command::new(&ui_exe);
        #[cfg(windows)]
        cmd.creation_flags(0x00000008);
        let _ = cmd.spawn();
    }

    Ok(())
}

fn register_native_messaging(dir: &Path) -> Result<(), String> {
    let bridge_path = dir.join("nova-bridge.exe");
    let bridge_escaped = bridge_path.to_string_lossy().replace('\\', "\\\\");

    let chromium_manifest = format!(
        r#"{{
  "name": "{NATIVE_HOST_NAME}",
  "description": "NOVA Download Manager Native Messaging Host",
  "path": "{bridge_escaped}",
  "type": "stdio",
  "allowed_origins": [
    "chrome-extension://{CHROMIUM_EXTENSION_ID}/",
    "chrome-extension://{CHROME_STORE_EXTENSION_ID}/"
  ]
}}"#
    );

    let firefox_manifest = format!(
        r#"{{
  "name": "{NATIVE_HOST_NAME}",
  "description": "NOVA Download Manager Native Messaging Host",
  "path": "{bridge_escaped}",
  "type": "stdio",
  "allowed_extensions": [
    "{FIREFOX_EXTENSION_ID}"
  ]
}}"#
    );

    let c_path = dir.join("com.nova.downloadmanager.chromium.json");
    let f_path = dir.join("com.nova.downloadmanager.firefox.json");
    fs::write(&c_path, chromium_manifest).map_err(|e| e.to_string())?;
    fs::write(&f_path, firefox_manifest).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let chromium_keys = [
            format!(r"Software\Google\Chrome\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\Microsoft\Edge\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
        ];
        for key_path in chromium_keys {
            if let Ok((k, _)) = hkcu.create_subkey(&key_path) {
                let _ = k.set_value("", &c_path.to_string_lossy().as_ref());
            }
        }
        let ff_key = format!(r"Software\Mozilla\NativeMessagingHosts\{NATIVE_HOST_NAME}");
        if let Ok((k, _)) = hkcu.create_subkey(&ff_key) {
            let _ = k.set_value("", &f_path.to_string_lossy().as_ref());
        }

        // Auto-install from Chrome Web Store when approved
        let ext_keys = [
            format!(r"Software\Google\Chrome\Extensions\{CHROME_STORE_EXTENSION_ID}"),
            format!(r"Software\Microsoft\Edge\Extensions\{CHROME_STORE_EXTENSION_ID}"),
            format!(r"Software\BraveSoftware\Brave-Browser\Extensions\{CHROME_STORE_EXTENSION_ID}"),
        ];
        for ext_key in ext_keys {
            if let Ok((k, _)) = hkcu.create_subkey(&ext_key) {
                let _ = k.set_value("update_url", &"https://clients2.google.com/service/update2/crx");
            }
        }
    }

    Ok(())
}

fn register_windows_integration(dir: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        if let Ok((run, _)) = hkcu.create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") {
            let cmd = format!("\"{}\" --background", dir.join("nova-agent.exe").display());
            let _ = run.set_value("NOVADownloadManagerAgent", &cmd);
        }

        if let Ok((uninst, _)) = hkcu.create_subkey(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NOVADownloadManager",
        ) {
            let uninst_cmd = format!(
                "\"{}\" --uninstall",
                dir.join("nova-installer.exe").display()
            );
            let _ = uninst.set_value("DisplayName", &APP_NAME);
            let _ = uninst.set_value("DisplayIcon", &dir.join("nova.exe").to_string_lossy().as_ref());
            let _ = uninst.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"));
            let _ = uninst.set_value("Publisher", &"NOVA Software");
            let _ = uninst.set_value("InstallLocation", &dir.to_string_lossy().as_ref());
            let _ = uninst.set_value("UninstallString", &uninst_cmd);
            let _ = uninst.set_value("NoModify", &1u32);
            let _ = uninst.set_value("NoRepair", &1u32);
        }
    }
    Ok(())
}

fn start_menu_folder() -> Option<PathBuf> {
    dirs::data_dir().map(|d| {
        d.join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("NOVA Download Manager")
    })
}

fn create_start_menu_shortcuts(dir: &Path) {
    let Some(sm) = start_menu_folder() else {
        return;
    };
    let _ = fs::create_dir_all(&sm);
    let app_lnk = sm.join("NOVA Download Manager.lnk");
    let uninst_lnk = sm.join("NOVA Download Manager Kaldır.lnk");

    let ps_script = format!(
        r#"$ws = New-Object -ComObject WScript.Shell
$s1 = $ws.CreateShortcut('{app_lnk}')
$s1.TargetPath = '{app_exe}'
$s1.WorkingDirectory = '{dir}'
$s1.Save()
$s2 = $ws.CreateShortcut('{uninst_lnk}')
$s2.TargetPath = '{uninst_exe}'
$s2.Arguments = '--uninstall'
$s2.WorkingDirectory = $env:TEMP
$s2.Save()
$desk = [Environment]::GetFolderPath('Desktop')
if ($desk) {{
    $s3 = $ws.CreateShortcut((Join-Path $desk 'NOVA Download Manager.lnk'))
    $s3.TargetPath = '{app_exe}'
    $s3.WorkingDirectory = '{dir}'
    $s3.Save()
}}"#,
        app_lnk = app_lnk.display(),
        app_exe = dir.join("nova.exe").display(),
        uninst_lnk = uninst_lnk.display(),
        uninst_exe = dir.join("nova-installer.exe").display(),
        dir = dir.display(),
    );

    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", &ps_script]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.status();
}

fn is_installed(dir: &Path) -> bool {
    if !dir.join("nova.exe").exists() {
        return false;
    }
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        return hkcu
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NOVADownloadManager")
            .is_ok();
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn schedule_dir_cleanup(dir: &Path) {
    if !dir.exists() {
        return;
    }
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let mut cmd = Command::new("cmd");
    cmd.current_dir(std::env::temp_dir());
    cmd.args([
        "/C",
        &format!(
            "ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"",
            dir.display()
        ),
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.spawn();
}

fn run_uninstall(wipe_all: bool) -> Result<(), String> {
    let _ = std::env::set_current_dir(std::env::temp_dir());
    kill_running_processes();

    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(run) = hkcu.open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            winreg::enums::KEY_SET_VALUE,
        ) {
            let _ = run.delete_value("NOVADownloadManagerAgent");
        }
        let _ = hkcu.delete_subkey_all(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NOVADownloadManager",
        );
        for key_path in [
            format!(r"Software\Google\Chrome\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\Microsoft\Edge\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\Mozilla\NativeMessagingHosts\{NATIVE_HOST_NAME}"),
            format!(r"Software\Google\Chrome\Extensions\{CHROME_STORE_EXTENSION_ID}"),
            format!(r"Software\Microsoft\Edge\Extensions\{CHROME_STORE_EXTENSION_ID}"),
            format!(r"Software\BraveSoftware\Brave-Browser\Extensions\{CHROME_STORE_EXTENSION_ID}"),
        ] {
            let _ = hkcu.delete_subkey_all(&key_path);
        }
    }

    if let Some(sm) = start_menu_folder() {
        let _ = fs::remove_dir_all(sm);
    }

    if let Some(desk) = dirs::desktop_dir() {
        let _ = fs::remove_file(desk.join("NOVA Download Manager.lnk"));
    }

    if wipe_all {
        let dir = install_dir();
        for fname in [
            "nova.exe",
            "nova-agent.exe",
            "nova-bridge.exe",
            "com.nova.downloadmanager.chromium.json",
            "com.nova.downloadmanager.firefox.json",
        ] {
            let _ = fs::remove_file(dir.join(fname));
        }
        let _ = fs::remove_dir_all(dir.join("extensions"));
    }

    Ok(())
}
