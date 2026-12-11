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

urlInput.value = dlUrl;
fileInput.value = initName;
sizePill.textContent = formatBytes(fileSize);

const initialCategory = detectCategory(initName, dlUrl);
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
    connections: Number(connsSelect.value) || 24,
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
