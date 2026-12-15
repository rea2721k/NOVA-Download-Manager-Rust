const filterInput = document.getElementById('filterInput');
const scanBtn = document.getElementById('scanBtn');
const rangeStart = document.getElementById('rangeStart');
const rangeEnd = document.getElementById('rangeEnd');
const applyRangeBtn = document.getElementById('applyRangeBtn');
const selectAllBtn = document.getElementById('selectAllBtn');
const clearSelBtn = document.getElementById('clearSelBtn');
const linkListEl = document.getElementById('linkList');
const sendNovaBtn = document.getElementById('sendNovaBtn');
const startBtn = document.getElementById('startBtn');
const stopBtn = document.getElementById('stopBtn');
const copyBtn = document.getElementById('copyBtn');
const txtBtn = document.getElementById('txtBtn');
const totalCountEl = document.getElementById('totalCount');
const progressCountEl = document.getElementById('progressCount');
const statusTextEl = document.getElementById('statusText');
const connBadge = document.getElementById('connBadge');
const openNovaBtn = document.getElementById('openNovaBtn');
const autoInterceptToggle = document.getElementById('autoInterceptToggle');
const minSizeInput = document.getElementById('minSizeInput');
const excludedHostsInput = document.getElementById('excludedHostsInput');
const urlBox = document.getElementById('urlBox');
const logEl = document.getElementById('log');

let scannedLinks = [];
let selectedIndices = new Set();
let collectedUrls = [];
let isCurrentlyRunning = false;

function getShortName(url, idx) {
  try {
    const raw = url.split('#')[1] || url.split('/').pop() || `Link ${idx + 1}`;
    return decodeURIComponent(raw);
  } catch {
    return `Link ${idx + 1}`;
  }
}

function updateConnectionBadge(connected) {
  connBadge.textContent = connected ? 'NOVA Bağlı' : 'NOVA Kapalı';
  connBadge.className = 'conn-badge ' + (connected ? 'conn-ok' : 'conn-err');
}
connBadge.style.cursor = 'pointer';
connBadge.title = 'Bağlantıyı Yeniden Kontrol Et';
connBadge.addEventListener('click', () => {
  connBadge.textContent = 'Kontrol...';
  chrome.runtime.sendMessage({ action: 'PING_NOVA' }, (res) => {
    updateConnectionBadge(!!(res && (res.agentConnected ?? res.desktopConnected)));
  });
});

function updateSelectionUI() {
  const total = scannedLinks.length;
  const selCount = selectedIndices.size;
  totalCountEl.textContent = `${total} / ${selCount}`;
  sendNovaBtn.textContent = `Çözümle ve NOVA'ya Gönder (${selCount})`;
  sendNovaBtn.disabled = isCurrentlyRunning || selCount === 0;
  startBtn.disabled = isCurrentlyRunning || selCount === 0;
  applyRangeBtn.disabled = isCurrentlyRunning || total === 0;
  selectAllBtn.disabled = isCurrentlyRunning || total === 0;
  clearSelBtn.disabled = isCurrentlyRunning || total === 0;
}

function renderLinkList() {
  if (!scannedLinks.length) {
    linkListEl.innerHTML = '<div style="color:#64748b;padding:6px;">Önce sayfadaki linkleri tarayın.</div>';
    updateSelectionUI();
    return;
  }

  linkListEl.innerHTML = '';
  scannedLinks.forEach((url, idx) => {
    const label = document.createElement('label');
    label.className = 'link-item';
    label.title = url;

    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = selectedIndices.has(idx);
    cb.disabled = isCurrentlyRunning;
    cb.addEventListener('change', (e) => {
      if (e.target.checked) selectedIndices.add(idx);
      else selectedIndices.delete(idx);
      chrome.storage.local.set({ novaSelected: Array.from(selectedIndices) });
      updateSelectionUI();
    });

    const span = document.createElement('span');
    span.textContent = `${idx + 1}. ${getShortName(url, idx)}`;

    label.appendChild(cb);
    label.appendChild(span);
    linkListEl.appendChild(label);
  });

  updateSelectionUI();
}

function renderState(state) {
  if (!state) return;
  isCurrentlyRunning = !!state.running;
  const targetTotal = state.total || selectedIndices.size || 0;
  collectedUrls = Array.isArray(state.collectedUrls) ? state.collectedUrls : [];
  const done = collectedUrls.length;

  progressCountEl.textContent = `${done} / ${targetTotal}`;
  statusTextEl.textContent = state.running ? 'Çözümleniyor...' : (state.status || 'Hazır');
  if (typeof (state.agentConnected ?? state.desktopConnected) === 'boolean') {
    updateConnectionBadge((state.agentConnected ?? state.desktopConnected));
  }

  stopBtn.disabled = !state.running;
  scanBtn.disabled = state.running;
  copyBtn.disabled = collectedUrls.length === 0;
  txtBtn.disabled = collectedUrls.length === 0;
  urlBox.value = collectedUrls.join('\n');

  if (Array.isArray(state.logs)) {
    logEl.innerHTML = '';
    state.logs.slice(-40).forEach(item => {
      const div = document.createElement('div');
      div.className = item.type || '';
      div.textContent = item.text;
      logEl.appendChild(div);
    });
    logEl.scrollTop = logEl.scrollHeight;
  }

  renderLinkList();
}

chrome.runtime.sendMessage({ action: 'PING_NOVA' }, (res) => {
  updateConnectionBadge(!!(res && (res.agentConnected ?? res.desktopConnected)));
});

chrome.storage.local.get(['novaState', 'novaLinks', 'novaSelected', 'novaFilter', 'novaAutoIntercept', 'novaMinSizeMb', 'novaExcludedHosts'], (res) => {
  if (Array.isArray(res.novaLinks)) {
    scannedLinks = res.novaLinks;
    rangeStart.max = scannedLinks.length || 1;
    rangeEnd.max = scannedLinks.length || 1;
    rangeEnd.value = scannedLinks.length || 1;
  }
  selectedIndices = Array.isArray(res.novaSelected)
    ? new Set(res.novaSelected)
    : new Set(scannedLinks.map((_, i) => i));
  if (typeof res.novaFilter === 'string') filterInput.value = res.novaFilter;
  autoInterceptToggle.checked = !!res.novaAutoIntercept;
  if (minSizeInput) minSizeInput.value = Number(res.novaMinSizeMb || 0);
  if (excludedHostsInput && typeof res.novaExcludedHosts === 'string') excludedHostsInput.value = res.novaExcludedHosts;

  renderState(res.novaState || {
    total: selectedIndices.size,
    collectedUrls: [],
    running: false,
    logs: []
  });
});

chrome.storage.onChanged.addListener((changes) => {
  if (changes.novaState) renderState(changes.novaState.newValue);
});

autoInterceptToggle.addEventListener('change', () => {
  chrome.storage.local.set({ novaAutoIntercept: autoInterceptToggle.checked });
});
if (minSizeInput) {
  minSizeInput.addEventListener('change', () => {
    const v = Math.max(0, Number(minSizeInput.value) || 0);
    minSizeInput.value = v;
    chrome.storage.local.set({ novaMinSizeMb: v });
  });
}
if (excludedHostsInput) {
  excludedHostsInput.addEventListener('change', () => {
    chrome.storage.local.set({ novaExcludedHosts: excludedHostsInput.value.trim() });
  });
}

scanBtn.addEventListener('click', async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !tab.id) return;

  const customFilter = filterInput.value.trim().toLowerCase();
  await chrome.storage.local.set({ novaFilter: filterInput.value });

  try {
    const results = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      args: [customFilter],
      func: (filterText) => {
        const knownHosts = [
          'fuckingfast.co', 'gofile.io', 'pixeldrain.com', 'mediafire.com', 'buzzheavier.com',
          '1fichier.com', 'mega.nz', 'qiwi.gg', 'vikingfile.com', 'datanodes.to', 'ddownload.com',
          'rapidgator.net', 'uploadhaven.com', 'krakenfiles.com', 'send.cm', 'ranoz.gg', 'akirabox.com',
          'workupload.com', 'filebin.net', 'catbox.moe', 'terabox.com', 'katfile.com', 'nitroflare.com',
          'turbobit.net', 'modsfire.com', 'drive.google.com', 'dropbox.com', 'sourceforge.net'
        ];
        const fileExtRegex = /\.(rar|zip|7z|tar|gz|iso|exe|bin|mp4|mkv|msi|pdf|apk|part)(\?.*|#.*)?$/i;
        const staticExtRegex = /\.(css|js|mjs|svg|ico|woff2?|ttf|eot|png|jpe?g|webp|gif)(\?.*)?$/i;
        const seen = new Set();
        const urls = [];
        const fallbackExternal = [];
        const tokens = filterText ? filterText.split(',').map(t => t.trim()).filter(Boolean) : [];
        const pageHost = location.hostname.toLowerCase();

        const consider = (raw) => {
          if (!raw || !raw.startsWith('http') || seen.has(raw)) return;
          const lower = raw.toLowerCase();
          if (staticExtRegex.test(lower)) return;
          const match = tokens.length > 0
            ? tokens.some(t => lower.includes(t))
            : (knownHosts.some(h => lower.includes(h)) || fileExtRegex.test(lower));
          if (match) {
            seen.add(raw);
            urls.push(raw);
          } else if (tokens.length === 0) {
            try {
              const h = new URL(raw).hostname.toLowerCase();
              if (h && h !== pageHost && !h.endsWith('.' + pageHost)) {
                fallbackExternal.push(raw);
              }
            } catch {}
          }
        };

        for (const a of document.querySelectorAll('a[href]')) {
          consider(a.href);
        }
        for (const el of document.querySelectorAll('textarea, pre, code')) {
          const txt = el.value || el.textContent || '';
          const matches = txt.match(/https?:\/\/[^\s"'<>]+/g) || [];
          for (const m of matches) consider(m.replace(/[,;.)]+$/, ''));
        }
        if (urls.length === 0 && fallbackExternal.length > 0) {
          for (const u of fallbackExternal) {
            if (!seen.has(u)) {
              seen.add(u);
              urls.push(u);
            }
          }
        }
        return urls;
      }
    });

    scannedLinks = (results && results[0] && results[0].result) || [];
    selectedIndices = new Set(scannedLinks.map((_, i) => i));
    rangeStart.value = 1;
    rangeStart.max = scannedLinks.length || 1;
    rangeEnd.value = scannedLinks.length || 1;
    rangeEnd.max = scannedLinks.length || 1;

    await chrome.storage.local.set({
      novaLinks: scannedLinks,
      novaSelected: Array.from(selectedIndices),
      novaState: {
        total: scannedLinks.length,
        collectedUrls: [],
        running: false,
        status: scannedLinks.length ? 'Hazır' : 'Link bulunamadı',
        logs: [{ text: `${scannedLinks.length} adet bağlantı bulundu.` }]
      }
    });
  } catch (err) {
    statusTextEl.textContent = 'Tarama hatası';
    logEl.textContent = `Hata: ${err.message}`;
  }
});

applyRangeBtn.addEventListener('click', () => {
  if (!scannedLinks.length) return;
  let start = parseInt(rangeStart.value, 10) || 1;
  let end = parseInt(rangeEnd.value, 10) || scannedLinks.length;
  start = Math.max(1, Math.min(start, scannedLinks.length));
  end = Math.max(1, Math.min(end, scannedLinks.length));
  if (start > end) [start, end] = [end, start];
  rangeStart.value = start;
  rangeEnd.value = end;

  selectedIndices.clear();
  for (let i = start - 1; i <= end - 1; i++) selectedIndices.add(i);
  chrome.storage.local.set({ novaSelected: Array.from(selectedIndices) });
  renderLinkList();
});

selectAllBtn.addEventListener('click', () => {
  selectedIndices = new Set(scannedLinks.map((_, i) => i));
  rangeStart.value = 1;
  rangeEnd.value = scannedLinks.length || 1;
  chrome.storage.local.set({ novaSelected: Array.from(selectedIndices) });
  renderLinkList();
});

clearSelBtn.addEventListener('click', () => {
  selectedIndices.clear();
  chrome.storage.local.set({ novaSelected: [] });
  renderLinkList();
});

function getChosenLinks() {
  return Array.from(selectedIndices).sort((a, b) => a - b).map(i => scannedLinks[i]).filter(Boolean);
}

sendNovaBtn.addEventListener('click', () => {
  const chosen = getChosenLinks();
  if (chosen.length) chrome.runtime.sendMessage({ action: 'START', links: chosen, sendToNova: true });
});

startBtn.addEventListener('click', () => {
  const chosen = getChosenLinks();
  if (chosen.length) chrome.runtime.sendMessage({ action: 'START', links: chosen, sendToNova: false });
});

stopBtn.addEventListener('click', () => chrome.runtime.sendMessage({ action: 'STOP' }));

copyBtn.addEventListener('click', async () => {
  if (!collectedUrls.length) return;
  await navigator.clipboard.writeText(collectedUrls.join('\n'));
  const orig = copyBtn.textContent;
  copyBtn.textContent = 'Kopyalandı!';
  setTimeout(() => { copyBtn.textContent = orig; }, 1500);
});

txtBtn.addEventListener('click', () => {
  if (!collectedUrls.length) return;
  const blob = new Blob([collectedUrls.join('\n')], { type: 'text/plain;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = 'direct_links.txt';
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
});

openNovaBtn.addEventListener('click', () => {
  chrome.runtime.sendMessage({ action: 'OPEN_NOVA' });
});
