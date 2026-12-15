const params = new URLSearchParams(window.location.search);
const dlUrl = params.get('url') || '';
const initName = params.get('fileName') || '';
const referrer = params.get('referrer') || '';
let knownFileSize = Number(params.get('fileSize') || '0');

const urlInput = document.getElementById('urlInput');
const copyUrlBtn = document.getElementById('copyUrlBtn');
const fileInput = document.getElementById('fileInput');
const categorySelect = document.getElementById('categorySelect');
const connsSelect = document.getElementById('connsSelect');
const turboBadge = document.getElementById('turboBadge');
const dirInput = document.getElementById('dirInput');
const rememberCheck = document.getElementById('rememberCheck');
const rememberLabel = document.getElementById('rememberLabel');
const sizePill = document.getElementById('sizePill');
const resumeMark = document.getElementById('resumeMark');
const browseFolderBtn = document.getElementById('browseFolderBtn');
const folderDropdownBtn = document.getElementById('folderDropdownBtn');
const folderDropdown = document.getElementById('folderDropdown');
const refreshBtn = document.getElementById('refreshBtn');
const settingsBtn = document.getElementById('settingsBtn');
const settingsPopover = document.getElementById('settingsPopover');
const closeSettingsBtn = document.getElementById('closeSettingsBtn');

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return 'Bilinmiyor';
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
sizePill.textContent = formatBytes(knownFileSize);

const initialCategory = detectCategory(guessed, dlUrl);
categorySelect.value = initialCategory;

const folderChipsEl = document.getElementById('folderChips');
const chipBrowseBtn = document.getElementById('chipBrowseBtn');
let resolvedHomeDir = '';

function inferHomeFromDir(pathStr) {
  const m = (pathStr || '').match(/^([A-Za-z]:\\Users\\[^\\]+)/i);
  return m ? m[1] : '';
}

function getChipTargetPath(key) {
  const home = resolvedHomeDir || inferHomeFromDir(dirInput.value.trim());
  if (!home) return '';
  switch (key) {
    case 'downloads': return `${home}\\Downloads`;
    case 'desktop': return `${home}\\Desktop`;
    case 'documents': return `${home}\\Documents`;
    case 'videos': return `${home}\\Videos`;
    case 'nova': return `${home}\\Downloads\\NOVA`;
    default: return '';
  }
}

function syncActiveChip() {
  const cur = dirInput.value.trim().toLowerCase();
  if (!folderChipsEl) return;
  for (const btn of folderChipsEl.querySelectorAll('.chip-btn[data-key]')) {
    const target = getChipTargetPath(btn.dataset.key).toLowerCase();
    btn.classList.toggle('active', !!target && cur === target);
  }
}

if (folderChipsEl) {
  folderChipsEl.querySelectorAll('.chip-btn[data-key]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const target = getChipTargetPath(btn.dataset.key);
      if (target) {
        dirInput.value = target;
        syncActiveChip();
        closeFolderDropdown();
      } else {
        openQuickFolders();
      }
    });
  });
}

if (chipBrowseBtn) {
  chipBrowseBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    openInlineBrowser(dirInput.value.trim() || null);
  });
}

dirInput.addEventListener('input', syncActiveChip);

function updateRememberText() {
  rememberLabel.textContent = `"${categorySelect.value}" kategorisi için bu yolu hatırla`;
}

function updateTurboBadge() {
  const c = Number(connsSelect.value) || 32;
  turboBadge.textContent = c >= 32 ? `${c} Parça • Turbo` : `${c} Parça`;
}
connsSelect.addEventListener('change', updateTurboBadge);
updateTurboBadge();

async function loadSavedPath() {
  const { novaCategoryPaths } = await chrome.storage.local.get('novaCategoryPaths');
  const map = novaCategoryPaths || {};
  if (map[categorySelect.value]) {
    dirInput.value = map[categorySelect.value];
  } else if (!dirInput.value.trim()) {
    try {
      const res = await chrome.runtime.sendMessage({ type: 'novaListFolders', path: null });
      if (res && res.path) {
        dirInput.value = res.path;
        const h = inferHomeFromDir(res.path);
        if (h) resolvedHomeDir = h;
      }
    } catch {}
  }
  updateRememberText();
  syncActiveChip();
}

categorySelect.addEventListener('change', loadSavedPath);
loadSavedPath();

async function probeUrl() {
  if (!dlUrl) return;
  try {
    const resp = await fetch(dlUrl, { method: 'HEAD', credentials: 'include' });
    const cdName = parseContentDisposition(resp.headers.get('content-disposition'));
    const cl = Number(resp.headers.get('content-length') || '0');
    const acceptRanges = (resp.headers.get('accept-ranges') || '').toLowerCase();
    if (cdName && (!fileInput.value.trim() || fileInput.value === guessed)) {
      fileInput.value = cdName;
      categorySelect.value = detectCategory(cdName, dlUrl);
      loadSavedPath();
    }
    if (cl > 0) {
      knownFileSize = cl;
      sizePill.textContent = formatBytes(cl);
    }
    if (acceptRanges === 'bytes' || cl > 0) {
      resumeMark.style.opacity = '1';
    }
  } catch {}
}

if (!fileInput.value.trim() || !knownFileSize) {
  probeUrl();
}

refreshBtn.addEventListener('click', async () => {
  refreshBtn.classList.add('active');
  await probeUrl();
  setTimeout(() => refreshBtn.classList.remove('active'), 350);
});

copyUrlBtn.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(urlInput.value);
    copyUrlBtn.classList.add('active');
    setTimeout(() => copyUrlBtn.classList.remove('active'), 700);
  } catch {}
});

// Settings popover inside popup
settingsBtn.addEventListener('click', (e) => {
  e.stopPropagation();
  closeFolderDropdown();
  const isOpen = settingsPopover.classList.toggle('open');
  settingsBtn.classList.toggle('active', isOpen);
});
closeSettingsBtn.addEventListener('click', () => {
  settingsPopover.classList.remove('open');
  settingsBtn.classList.remove('active');
});

// In-popup Folder Dropdown & Subfolder Browser
let dropdownMode = 'closed'; // 'closed' | 'quick' | 'browse'
let currentBrowsePath = '';

function closeFolderDropdown() {
  dropdownMode = 'closed';
  folderDropdown.classList.remove('open');
  folderDropdownBtn.classList.remove('active');
  browseFolderBtn.classList.remove('active');
}

function selectFolderPath(path) {
  if (path) {
    dirInput.value = path;
    syncActiveChip();
  }
  closeFolderDropdown();
}

function buildFallbackQuickFolders() {
  const cur = dirInput.value.trim();
  const m = cur.match(/^([A-Za-z]:\\Users\\[^\\]+)/i);
  if (!m) return [];
  const home = m[1];
  return [
    { label: 'İndirilenler', path: `${home}\\Downloads` },
    { label: 'NOVA Klasörü', path: `${home}\\Downloads\\NOVA` },
    { label: 'Masaüstü', path: `${home}\\Desktop` },
    { label: 'Belgeler', path: `${home}\\Documents` },
    { label: 'Videolar', path: `${home}\\Videos` }
  ];
}

async function openQuickFolders() {
  settingsPopover.classList.remove('open');
  settingsBtn.classList.remove('active');
  if (dropdownMode === 'quick') {
    closeFolderDropdown();
    return;
  }
  dropdownMode = 'quick';
  folderDropdownBtn.classList.add('active');
  browseFolderBtn.classList.remove('active');
  folderDropdown.innerHTML = '<div style="padding:10px;color:#9494a6;font-size:11.5px;">Klasörler yükleniyor...</div>';
  folderDropdown.classList.add('open');

  const [{ novaRecentFolders }, res] = await Promise.all([
    chrome.storage.local.get('novaRecentFolders'),
    chrome.runtime.sendMessage({ type: 'novaListFolders', path: dirInput.value.trim() || null }).catch(() => null)
  ]);

  const quick = (res && Array.isArray(res.quickFolders) && res.quickFolders.length > 0) ? res.quickFolders : buildFallbackQuickFolders();
  const recent = Array.isArray(novaRecentFolders) ? novaRecentFolders : [];

  folderDropdown.innerHTML = '';

  const addEntry = (label, path, accent = '#56ccf2') => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'dd-item';
    btn.innerHTML = `
      <span class="dd-item-left">
        <span class="dd-dot" style="background:${accent}"></span>
        <span>${label}</span>
      </span>
      <span class="dd-path">${path}</span>
    `;
    btn.addEventListener('click', () => selectFolderPath(path));
    folderDropdown.appendChild(btn);
  };

  for (const q of quick) {
    addEntry(q.label, q.path, '#56ccf2');
  }

  const quickSet = new Set(quick.map((q) => q.path.toLowerCase()));
  const extraRecent = recent.filter((p) => p && !quickSet.has(p.toLowerCase())).slice(0, 4);
  if (extraRecent.length > 0) {
    const sep = document.createElement('div');
    sep.className = 'dd-sep';
    folderDropdown.appendChild(sep);
    for (const r of extraRecent) {
      const name = r.split(/[/\\]/).filter(Boolean).pop() || r;
      addEntry(name, r, '#a855f7');
    }
  }

  const sep2 = document.createElement('div');
  sep2.className = 'dd-sep';
  folderDropdown.appendChild(sep2);

  const browseEntry = document.createElement('button');
  browseEntry.type = 'button';
  browseEntry.className = 'dd-item';
  browseEntry.innerHTML = `
    <span class="dd-item-left">
      <span class="dd-dot" style="background:#22c55e"></span>
      <span>Alt Klasörlere Gözat...</span>
    </span>
    <span class="dd-path">Popup içi gezgin</span>
  `;
  browseEntry.addEventListener('click', (e) => {
    e.stopPropagation();
    openInlineBrowser(dirInput.value.trim() || (res && res.path) || '');
  });
  folderDropdown.appendChild(browseEntry);
}

async function openInlineBrowser(targetPath) {
  settingsPopover.classList.remove('open');
  settingsBtn.classList.remove('active');
  dropdownMode = 'browse';
  browseFolderBtn.classList.add('active');
  folderDropdownBtn.classList.remove('active');
  folderDropdown.innerHTML = '<div style="padding:10px;color:#9494a6;font-size:11.5px;">Klasör içeriği okunuyor...</div>';
  folderDropdown.classList.add('open');

  const res = await chrome.runtime.sendMessage({
    type: 'novaListFolders',
    path: targetPath || null
  }).catch(() => null);

  if (!res || !res.path) {
    closeFolderDropdown();
    try {
      const picked = await chrome.runtime.sendMessage({ type: 'novaPickFolder' });
      if (picked && picked.path) {
        dirInput.value = picked.path;
      }
    } catch {}
    return;
  }

  currentBrowsePath = res.path;
  folderDropdown.innerHTML = '';

  const bar = document.createElement('div');
  bar.className = 'dd-browser-bar';

  const pathEl = document.createElement('div');
  pathEl.className = 'dd-browser-path';
  pathEl.textContent = currentBrowsePath;
  pathEl.title = currentBrowsePath;
  bar.appendChild(pathEl);

  if (res.parentPath) {
    const upBtn = document.createElement('button');
    upBtn.type = 'button';
    upBtn.className = 'dd-mini-btn';
    upBtn.textContent = '⬆ Üst';
    upBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      openInlineBrowser(res.parentPath);
    });
    bar.appendChild(upBtn);
  }

  const pickBtn = document.createElement('button');
  pickBtn.type = 'button';
  pickBtn.className = 'dd-mini-btn select-here';
  pickBtn.textContent = '✓ Seç';
  pickBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    selectFolderPath(currentBrowsePath);
  });
  bar.appendChild(pickBtn);

  folderDropdown.appendChild(bar);

  const subs = Array.isArray(res.subfolders) ? res.subfolders : [];
  if (subs.length === 0) {
    const empty = document.createElement('div');
    empty.style.cssText = 'padding:8px 10px;color:#9494a6;font-size:11.5px;';
    empty.textContent = 'Alt klasör yok — "✓ Seç" ile bu klasörü kullanabilirsiniz.';
    folderDropdown.appendChild(empty);
  } else {
    const sepChar = currentBrowsePath.includes('\\') ? '\\' : '/';
    const base = currentBrowsePath.endsWith(sepChar)
      ? currentBrowsePath.slice(0, -1)
      : currentBrowsePath;
    for (const sub of subs) {
      const fullSub = `${base}${sepChar}${sub}`;
      const item = document.createElement('button');
      item.type = 'button';
      item.className = 'dd-item';
      item.innerHTML = `
        <span class="dd-item-left">
          <span class="dd-dot" style="background:#7c7cf5"></span>
          <span>${sub}</span>
        </span>
        <span class="dd-path">Aç ›</span>
      `;
      item.addEventListener('click', (e) => {
        e.stopPropagation();
        openInlineBrowser(fullSub);
      });
      folderDropdown.appendChild(item);
    }
  }
}

folderDropdownBtn.addEventListener('click', (e) => {
  e.stopPropagation();
  openQuickFolders();
});

browseFolderBtn.addEventListener('click', (e) => {
  e.stopPropagation();
  if (dropdownMode === 'browse') {
    closeFolderDropdown();
  } else {
    openInlineBrowser(dirInput.value.trim() || null);
  }
});

document.addEventListener('click', (e) => {
  if (!folderDropdown.contains(e.target) && e.target !== folderDropdownBtn && e.target !== browseFolderBtn) {
    closeFolderDropdown();
  }
  if (!settingsPopover.contains(e.target) && e.target !== settingsBtn) {
    settingsPopover.classList.remove('open');
    settingsBtn.classList.remove('active');
  }
});

async function submitDownload(autoStart) {
  const cat = categorySelect.value;
  const dir = dirInput.value.trim();
  if (dir) {
    const { novaRecentFolders } = await chrome.storage.local.get('novaRecentFolders');
    const prev = Array.isArray(novaRecentFolders) ? novaRecentFolders : [];
    const nextRecent = [dir, ...prev.filter((p) => p.toLowerCase() !== dir.toLowerCase())].slice(0, 8);
    await chrome.storage.local.set({ novaRecentFolders: nextRecent });
  }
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

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    window.close();
  } else if (e.key === 'Enter' && e.target.tagName !== 'SELECT' && e.target.tagName !== 'BUTTON') {
    e.preventDefault();
    submitDownload(true);
  }
});
