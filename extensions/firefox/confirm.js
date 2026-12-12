const params = new URLSearchParams(window.location.search);
const dlUrl = params.get('url') || '';
const initName = params.get('fileName') || '';
const referrer = params.get('referrer') || '';
const fileSize = Number(params.get('fileSize') || '0');

const urlInput = document.getElementById('urlInput');
const fileInput = document.getElementById('fileInput');
const categorySelect = document.getElementById('categorySelect');
const connsSelect = document.getElementById('connsSelect');
const dirInput = document.getElementById('dirInput');
const rememberCheck = document.getElementById('rememberCheck');
const rememberLabel = document.getElementById('rememberLabel');
const sizePill = document.getElementById('sizePill');
const browseBtn = document.getElementById('browseBtn');

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return 'Boyut: Bilinmiyor';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v.toFixed(i === 0 ? 0 : 2)} ${units[i]}`;
}

function detectCategory(name, url) {
  const target = (name || url || '').toLowerCase().split('?')[0].split('#')[0];
  if (/\.(zip|rar|7z|tar|gz|xz|iso|bz2)$/.test(target)) return 'Sıkıştırılmış';
  if (/\.(exe|msi|msix|bat|cmd|apk|dmg)$/.test(target)) return 'Programlar';
  if (/\.(mp4|mkv|avi|mov|webm|flv|wmv)$/.test(target)) return 'Videolar';
  if (/\.(pdf|doc|docx|xls|xlsx|ppt|pptx|txt|csv)$/.test(target)) return 'Belgeler';
  return 'Genel';
}

function parseContentDisposition(cd) {
  if (!cd) return '';
  const mStar = cd.match(/filename\*\s*=\s*(?:UTF-8''|utf-8'')?([^;\r\n]+)/i);
  if (mStar && mStar[1]) {
    try {
      return decodeURIComponent(mStar[1].trim().replace(/^["']|["']$/g, ''));
    } catch {
      return mStar[1].trim().replace(/^["']|["']$/g, '');
    }
  }
  const m = cd.match(/filename\s*=\s*("?)([^";\r\n]+)\1/i);
  if (m && m[2]) return m[2].trim();
  return '';
}

function guessNameFromUrls(url, ref) {
  for (const candidate of [ref, url]) {
    if (!candidate) continue;
    const hashIdx = candidate.indexOf('#');
    if (hashIdx !== -1) {
      const frag = candidate.slice(hashIdx + 1).trim();
      if (frag && /\.[a-z0-9]{2,6}$/i.test(frag)) {
        try { return decodeURIComponent(frag); } catch { return frag; }
      }
    }
  }
  try {
    const u = new URL(url);
    const seg = u.pathname.split('/').filter(Boolean).pop() || '';
    if (seg && /\.[a-z0-9]{2,6}$/i.test(seg)) {
      return decodeURIComponent(seg);
    }
  } catch {}
  return '';
}

urlInput.value = dlUrl;
const guessed = initName || guessNameFromUrls(dlUrl, referrer);
fileInput.value = guessed;
sizePill.textContent = formatBytes(fileSize);

const initialCategory = detectCategory(guessed, dlUrl);
categorySelect.value = initialCategory;

function updateRememberText() {
  rememberLabel.textContent = `"${categorySelect.value}" kategorisi için bu yolu hatırla`;
}

async function loadSavedPath() {
  const { novaCategoryPaths } = await chrome.storage.local.get('novaCategoryPaths');
  const map = novaCategoryPaths || {};
  dirInput.value = map[categorySelect.value] || '';
  updateRememberText();
}

categorySelect.addEventListener('change', loadSavedPath);
loadSavedPath();

// Live probe if filename or size is missing
if (!fileInput.value.trim() || !fileSize) {
  (async () => {
    try {
      const resp = await fetch(dlUrl, { method: 'HEAD', credentials: 'include' });
      const cdName = parseContentDisposition(resp.headers.get('content-disposition'));
      const cl = Number(resp.headers.get('content-length') || '0');
      if (cdName && !fileInput.value.trim()) {
        fileInput.value = cdName;
        categorySelect.value = detectCategory(cdName, dlUrl);
        loadSavedPath();
      }
      if (cl > 0 && !fileSize) {
        sizePill.textContent = formatBytes(cl);
      }
    } catch {}
  })();
}

browseBtn.addEventListener('click', async () => {
  browseBtn.disabled = true;
  browseBtn.textContent = '...';
  try {
    const res = await chrome.runtime.sendMessage({ type: 'novaPickFolder' });
    if (res && res.path) {
      dirInput.value = res.path;
    }
  } finally {
    browseBtn.disabled = false;
    browseBtn.textContent = 'Gözat...';
  }
});

async function submitDownload(autoStart) {
  const cat = categorySelect.value;
  const dir = dirInput.value.trim();
  if (rememberCheck.checked) {
    const { novaCategoryPaths } = await chrome.storage.local.get('novaCategoryPaths');
    const map = { ...(novaCategoryPaths || {}) };
    if (dir) {
      map[cat] = dir;
    } else {
      delete map[cat];
    }
    await chrome.storage.local.set({ novaCategoryPaths: map });
  }

  await chrome.runtime.sendMessage({
    type: 'novaConfirmDownload',
    url: dlUrl,
    fileName: fileInput.value.trim() || null,
    destinationDir: dir || null,
    connections: Number(connsSelect.value) || 32,
    autoStart,
    referrer: referrer || null
  });
  window.close();
}

document.getElementById('startBtn').addEventListener('click', () => submitDownload(true));
document.getElementById('laterBtn').addEventListener('click', () => submitDownload(false));
document.getElementById('cancelBtn').addEventListener('click', () => window.close());
document.getElementById('browserBtn').addEventListener('click', async () => {
  await chrome.runtime.sendMessage({ type: 'novaBypassBrowserDownload', url: dlUrl });
  window.close();
});
