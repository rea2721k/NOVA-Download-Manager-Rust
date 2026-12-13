use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::aes::Aes256;
use aes_gcm::{Aes256Gcm, AesGcm, KeyInit, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use nova_core::{infer_filename_from_url, sanitize_filename, CollectedLink};
use pbkdf2::pbkdf2_hmac;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::Client;
use scraper::{Html, Selector};
use serde_json::Value;
use sha2::Sha256;
use std::collections::HashSet;
use std::io::Read;
use std::time::Duration;
use url::Url;

type Aes256Gcm16 = AesGcm<Aes256, U16>;

const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const FILE_EXTENSIONS: &[&str] = &[
    ".zip", ".rar", ".7z", ".tar", ".gz", ".xz", ".bz2", ".iso", ".exe", ".msi", ".msix",
    ".mp4", ".mkv", ".avi", ".mov", ".webm", ".mp3", ".flac", ".wav", ".pdf", ".docx",
    ".xlsx", ".pptx", ".apk", ".bin", ".part", ".001", ".002", ".003", ".dmg", ".deb",
];

const STATIC_WEB_ASSETS: &[&str] = &[
    ".css", ".js", ".mjs", ".svg", ".ico", ".woff", ".woff2", ".ttf", ".eot", ".png", ".jpg",
    ".jpeg", ".webp", ".gif",
];

const HOSTER_DOMAINS: &[&str] = &[
    "fuckingfast.co",
    "buzzheavier.com",
    "pixeldrain.com",
    "gofile.io",
    "mediafire.com",
    "mega.nz",
    "1fichier.com",
    "qiwi.gg",
    "vikingfile.com",
    "datanodes.to",
    "ddownload.com",
    "rapidgator.net",
    "uploadhaven.com",
    "krakenfiles.com",
    "send.cm",
    "ranoz.gg",
    "akirabox.com",
    "workupload.com",
    "filebin.net",
    "catbox.moe",
    "terabox.com",
    "sourceforge.net",
    "katfile.com",
    "nitroflare.com",
    "turbobit.net",
    "modsfire.com",
    "drive.google.com",
    "dropbox.com",
    "fikper.com",
    "hexload.com",
    "usersdrive.com",
    "uploady.io",
    "bowfile.com",
    "mirrored.to",
    "multiup.io",
    "filedot.to",
    "upfiles.com",
];

pub struct LinkCollector {
    client: Client,
}

impl LinkCollector {
    pub fn new() -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(CHROME_UA));
        let client = Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|e| format!("LinkCollector istemci hatası: {e}"))?;
        Ok(Self { client })
    }

    pub async fn collect(&self, raw_url: &str) -> Result<(Vec<CollectedLink>, Option<String>), String> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Err("Lütfen geçerli bir URL girin.".to_string());
        }

        let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };

        let parsed = Url::parse(&normalized).map_err(|e| format!("Geçersiz URL: {e}"))?;

        // Check if URL has a PrivateBin-style fragment + query (e.g. ?5e71ac5bf424ed61#Base58Key)
        if let Some(fragment) = parsed.fragment() {
            let frag = fragment.trim();
            if !frag.is_empty() && parsed.query().is_some() && is_likely_privatebin_key(frag) {
                match self.try_privatebin(&parsed, frag).await {
                    Ok(links) => {
                        return Ok((links, Some("PrivateBin Şifreli İçerik".to_string())));
                    }
                    Err(e) => {
                        return Err(format!("PrivateBin çözülemedi: {e}"));
                    }
                }
            }
        }

        // Generic HTML & embedded URL scraping
        self.scrape_html(&parsed).await
    }

    async fn try_privatebin(&self, parsed: &Url, fragment: &str) -> Result<Vec<CollectedLink>, String> {
        let mut api_url = parsed.clone();
        api_url.set_fragment(None);

        let resp = self
            .client
            .get(api_url.as_str())
            .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
            .header("X-Requested-With", "JSONHttpRequest")
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }

        let body_text = resp.text().await.map_err(|e| e.to_string())?;
        let json: Value = serde_json::from_str(&body_text)
            .map_err(|_| "Sunucu JSON yerine HTML döndürdü (koruma veya geçersiz paste)".to_string())?;

        if json.get("status").and_then(|v| v.as_i64()) != Some(0) {
            let msg = json
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("PrivateBin hata durumu");
            return Err(msg.to_string());
        }

        let adata = json.get("adata").ok_or("adata eksik")?;
        let spec = adata
            .get(0)
            .and_then(|v| v.as_array())
            .ok_or("cipher spec eksik")?;

        let iv_b64 = spec.get(0).and_then(|v| v.as_str()).ok_or("iv eksik")?;
        let salt_b64 = spec.get(1).and_then(|v| v.as_str()).ok_or("salt eksik")?;
        let iterations = spec.get(2).and_then(|v| v.as_u64()).unwrap_or(100_000) as u32;
        let compression = spec.get(7).and_then(|v| v.as_str()).unwrap_or("none");

        let iv = B64.decode(iv_b64).map_err(|e| format!("IV decode: {e}"))?;
        let salt = B64.decode(salt_b64).map_err(|e| format!("Salt decode: {e}"))?;
        let ct_b64 = json.get("ct").and_then(|v| v.as_str()).ok_or("ct eksik")?;
        let ct = B64.decode(ct_b64).map_err(|e| format!("CT decode: {e}"))?;

        let mut raw_key = bs58::decode(fragment.trim())
            .into_vec()
            .map_err(|e| format!("Base58 anahtar hatası: {e}"))?;
        if raw_key.len() < 32 {
            let mut padded = vec![0u8; 32 - raw_key.len()];
            padded.extend_from_slice(&raw_key);
            raw_key = padded;
        }

        let mut derived_key = [0u8; 32];
        pbkdf2_hmac::<Sha256>(&raw_key, &salt, iterations, &mut derived_key);

        let adata_str = serde_json::to_string(adata).map_err(|e| e.to_string())?;
        let payload = Payload {
            msg: &ct,
            aad: adata_str.as_bytes(),
        };

        let decrypted = match iv.len() {
            16 => {
                let cipher = Aes256Gcm16::new_from_slice(&derived_key).map_err(|e| e.to_string())?;
                let nonce = Nonce::<U16>::from_slice(&iv);
                cipher
                    .decrypt(nonce, payload)
                    .map_err(|_| "AES-256-GCM (128-bit IV) şifre çözme başarısız".to_string())?
            }
            12 => {
                let cipher = Aes256Gcm::new_from_slice(&derived_key).map_err(|e| e.to_string())?;
                let nonce = Nonce::<U12>::from_slice(&iv);
                cipher
                    .decrypt(nonce, payload)
                    .map_err(|_| "AES-256-GCM (96-bit IV) şifre çözme başarısız".to_string())?
            }
            other => {
                return Err(format!("Desteklenmeyen IV uzunluğu: {other} bayt"));
            }
        };

        let plain_bytes = if compression == "zlib" {
            let mut dec = DeflateDecoder::new(&decrypted[..]);
            let mut out = Vec::new();
            if dec.read_to_end(&mut out).is_ok() && !out.is_empty() {
                out
            } else {
                let mut zdec = ZlibDecoder::new(&decrypted[..]);
                let mut zout = Vec::new();
                zdec.read_to_end(&mut zout)
                    .map_err(|e| format!("Sıkıştırma açma hatası: {e}"))?;
                zout
            }
        } else {
            decrypted
        };

        let plain_text = String::from_utf8_lossy(&plain_bytes);
        let paste_text = if let Ok(v) = serde_json::from_str::<Value>(&plain_text) {
            v.get("paste")
                .and_then(|p| p.as_str())
                .unwrap_or(&plain_text)
                .to_string()
        } else {
            plain_text.into_owned()
        };

        Ok(extract_urls_from_text(&paste_text))
    }

    async fn scrape_html(&self, base_url: &Url) -> Result<(Vec<CollectedLink>, Option<String>), String> {
        let resp = self
            .client
            .get(base_url.as_str())
            .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .send()
            .await
            .map_err(|e| format!("Sayfa açılamadı: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("HTTP {} hatası", resp.status().as_u16()));
        }

        let mut cookie_header = collect_set_cookies(resp.headers());
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut current_url = resp.url().clone();
        let mut body_str = resp.text().await.map_err(|e| e.to_string())?;

        // Auto-submit interstitial link-protector POST forms (up to 2 steps, e.g. keeplinks.org "Click To Proceed")
        for _ in 0..2 {
            let Some((form_url, form_fields)) = find_protector_post_form(&current_url, &body_str) else {
                break;
            };
            let mut post_req = self
                .client
                .post(form_url.as_str())
                .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .header(reqwest::header::REFERER, current_url.as_str())
                .form(&form_fields);
            if !cookie_header.is_empty() {
                post_req = post_req.header(reqwest::header::COOKIE, &cookie_header);
            }
            let Ok(post_resp) = post_req.send().await else {
                break;
            };
            let new_cookies = collect_set_cookies(post_resp.headers());
            if !new_cookies.is_empty() {
                if cookie_header.is_empty() {
                    cookie_header = new_cookies;
                } else {
                    cookie_header = format!("{cookie_header}; {new_cookies}");
                }
            }
            if !post_resp.status().is_success() {
                break;
            }
            current_url = post_resp.url().clone();
            match post_resp.text().await {
                Ok(post_html) if !post_html.is_empty() => {
                    body_str = post_html;
                }
                _ => break,
            }
        }

        if content_type.contains("text/plain") || content_type.contains("application/json") {
            let direct = extract_urls_from_text(&body_str);
            return Ok((direct, Some(base_url.host_str().unwrap_or("Metin").to_string())));
        }

        let document = Html::parse_document(&body_str);
        let title = Selector::parse("title")
            .ok()
            .and_then(|sel| document.select(&sel).next())
            .map(|el| el.text().collect::<String>().trim().to_string())
            .filter(|s| !s.is_empty());

        let mut seen = HashSet::new();
        let mut results = Vec::new();
        let mut fallback_links = Vec::new();

        if let Ok(sel) = Selector::parse("a[href], video[src], source[src], audio[src]") {
            for el in document.select(&sel) {
                let raw_attr = el.value().attr("href").or_else(|| el.value().attr("src"));
                let Some(attr) = raw_attr else { continue };
                let trimmed_attr = attr.trim();
                if trimmed_attr.is_empty()
                    || trimmed_attr.starts_with('#')
                    || trimmed_attr.starts_with("javascript:")
                    || trimmed_attr.starts_with("mailto:")
                {
                    continue;
                }
                let Ok(joined) = current_url.join(trimmed_attr) else {
                    continue;
                };
                if joined.scheme() != "http" && joined.scheme() != "https" {
                    continue;
                }
                let url_str = joined.to_string();
                if !seen.insert(url_str.clone()) {
                    continue;
                }

                let has_download_attr = el.value().attr("download").is_some();
                let label = el.text().collect::<String>().trim().to_string();
                let host = joined.host_str().unwrap_or("web").to_string();

                if let Some(kind) = classify_url(&joined).or_else(|| {
                    if has_download_attr {
                        Some("Doğrudan İndirme".to_string())
                    } else {
                        None
                    }
                }) {
                    let file_name = choose_display_filename(&joined, &url_str, &label);
                    results.push(CollectedLink {
                        url: url_str,
                        file_name,
                        host,
                        kind,
                        selected: true,
                    });
                } else if !is_static_asset(&joined) && fallback_links.len() < 120 {
                    let file_name = choose_display_filename(&joined, &url_str, &label);
                    fallback_links.push(CollectedLink {
                        url: url_str,
                        file_name,
                        host,
                        kind: "Sayfa Bağlantısı".to_string(),
                        selected: false,
                    });
                }
            }
        }

        for extra in extract_urls_from_text(&body_str) {
            if seen.insert(extra.url.clone()) && extra.kind != "Çözülen Bağlantı" {
                results.push(extra);
            }
        }

        if results.is_empty() && !fallback_links.is_empty() {
            results = fallback_links;
        }

        if results.is_empty() {
            let lower_body = body_str.to_ascii_lowercase();
            if lower_body.contains("cf-turnstile")
                || lower_body.contains("g-recaptcha")
                || lower_body.contains("h-captcha")
                || lower_body.contains("just a moment")
                || lower_body.contains("checking your browser")
            {
                return Err("Sayfa CAPTCHA/Cloudflare koruması içeriyor. Sayfayı tarayıcıda açıp doğrulamayı geçtikten sonra sağ tık -> 'NOVA: Sayfadaki İndirme Linklerini Topla' veya 'NOVA: Tüm Linkleri İndir' butonunu kullanın.".to_string());
            }
        }

        Ok((results, title))
    }
}

fn is_likely_privatebin_key(frag: &str) -> bool {
    !frag.contains('.')
        && !frag.contains('/')
        && frag.len() >= 20
        && frag.len() <= 64
        && frag.chars().all(|c| c.is_ascii_alphanumeric())
}

fn choose_display_filename(parsed: &Url, url_str: &str, label: &str) -> String {
    if let Some(frag) = parsed.fragment() {
        let f = frag.trim();
        if !f.is_empty() && f.contains('.') && !f.contains('/') && f.len() < 140 {
            return sanitize_filename(f);
        }
    }
    if !label.is_empty() && label.len() < 110 && label.contains('.') && !label.contains(' ') {
        return sanitize_filename(label);
    }
    infer_filename_from_url(url_str)
}

fn is_static_asset(url: &Url) -> bool {
    let lower = url.path().to_ascii_lowercase();
    STATIC_WEB_ASSETS.iter().any(|ext| lower.ends_with(ext))
}

fn classify_url(url: &Url) -> Option<String> {
    let lower_path = url.path().to_ascii_lowercase();
    if FILE_EXTENSIONS.iter().any(|ext| lower_path.ends_with(ext)) {
        return Some("Doğrudan Dosya".to_string());
    }
    if let Some(frag) = url.fragment() {
        let lower_frag = frag.to_ascii_lowercase();
        if FILE_EXTENSIONS.iter().any(|ext| lower_frag.ends_with(ext)) {
            return Some("Parça / Dosya".to_string());
        }
    }
    if let Some(host) = url.host_str() {
        let lower_host = host.to_ascii_lowercase();
        if HOSTER_DOMAINS.iter().any(|d| lower_host.contains(d)) {
            return Some("Dosya Sunucusu".to_string());
        }
    }
    None
}

pub fn extract_urls_from_text(text: &str) -> Vec<CollectedLink> {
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
                    || matches!(c, '"' | '\'' | '<' | '>' | '[' | ']' | '{' | '}' | '\\' | '`')
            })
            .unwrap_or(rest.len());
        let raw_candidate = rest[..end_rel].trim_end_matches(|c: char| matches!(c, ',' | ';' | '.' | ')'));
        idx = start + end_rel.max(1);

        let Ok(parsed) = Url::parse(raw_candidate) else {
            continue;
        };
        if is_static_asset(&parsed) {
            continue;
        }
        let s = parsed.to_string();
        if !seen.insert(s.clone()) {
            continue;
        }
        let host = parsed.host_str().unwrap_or("web").to_string();
        let kind = classify_url(&parsed).unwrap_or_else(|| "Çözülen Bağlantı".to_string());
        let file_name = choose_display_filename(&parsed, &s, "");
        out.push(CollectedLink {
            url: s,
            file_name,
            host,
            kind,
            selected: true,
        });
    }

    out
}

fn collect_set_cookies(headers: &HeaderMap) -> String {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .map(str::trim)
        .filter(|kv| kv.contains('='))
        .collect::<Vec<_>>()
        .join("; ")
}

fn find_protector_post_form(base_url: &Url, html: &str) -> Option<(Url, Vec<(String, String)>)> {
    let doc = Html::parse_document(html);
    let form_sel = Selector::parse("form").ok()?;
    let input_sel = Selector::parse("input, button").ok()?;
    let host_lower = base_url.host_str().unwrap_or("").to_ascii_lowercase();
    let is_known_protector = host_lower.contains("keeplinks")
        || host_lower.contains("filecrypt")
        || host_lower.contains("linkvertise")
        || host_lower.contains("ouo.");

    for form in doc.select(&form_sel) {
        let method = form.value().attr("method").unwrap_or("get").to_ascii_lowercase();
        if method != "post" {
            continue;
        }
        let action_raw = form.value().attr("action").unwrap_or("").trim();
        let action_url = if action_raw.is_empty() {
            base_url.clone()
        } else {
            base_url.join(action_raw).ok()?
        };

        let mut fields = Vec::new();
        let mut has_proceed_hint = is_known_protector;
        for el in form.select(&input_sel) {
            let name = el.value().attr("name").unwrap_or("").trim();
            let typ = el.value().attr("type").unwrap_or("").to_ascii_lowercase();
            let val = el.value().attr("value").unwrap_or("").to_string();
            let val_lower = val.to_ascii_lowercase();
            let text_lower = el.text().collect::<String>().to_ascii_lowercase();
            if val_lower.contains("proceed")
                || val_lower.contains("continue")
                || val_lower.contains("unlock")
                || text_lower.contains("proceed")
                || text_lower.contains("continue")
                || text_lower.contains("unlock")
            {
                has_proceed_hint = true;
            }
            if !name.is_empty() && matches!(typ.as_str(), "" | "hidden" | "submit") {
                fields.push((name.to_string(), val));
            }
        }
        if has_proceed_hint && (!fields.is_empty() || is_known_protector) {
            return Some((action_url, fields));
        }
    }
    None
}
