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
const clearUrlsBtn = document.getElementById('clearUrlsBtn');
const totalCountEl = document.getElementById('totalCount');
const totalMiniEl = document.getElementById('totalMini');
const progressCountEl = document.getElementById('progressCount');
const statusTextEl = document.getElementById('statusText');
const versionPill = document.getElementById('versionPill');
const versionSub = document.getElementById('versionSub');
const versionWarn = document.getElementById('versionWarn');
const versionWarnText = document.getElementById('versionWarnText');
const connBadge = document.getElementById('connBadge');
const connText = document.getElementById('connText');
const activeCountVal = document.getElementById('activeCountVal');
const currentHostVal = document.getElementById('currentHostVal');
const openNovaBtn = document.getElementById('openNovaBtn');
const autoInterceptToggle = document.getElementById('autoInterceptToggle');
const videoBtnToggle = document.getElementById('videoBtnToggle');
const videoBtnText = document.getElementById('videoBtnText');
const minSizeInput = document.getElementById('minSizeInput');
const excludedHostsInput = document.getElementById('excludedHostsInput');
const toggleSiteBtn = document.getElementById('toggleSiteBtn');
const toggleSettingsBtn = document.getElementById('toggleSettingsBtn');
const toggleResultsBtn = document.getElementById('toggleResultsBtn');
const settingsDrawer = document.getElementById('settingsDrawer');
const resultsDrawer = document.getElementById('resultsDrawer');
const tabLinksBtn = document.getElementById('tabLinksBtn');
const tabOutputBtn = document.getElementById('tabOutputBtn');
const tabLinksPanel = document.getElementById('tabLinksPanel');
const tabOutputPanel = document.getElementById('tabOutputPanel');
const urlBox = document.getElementById('urlBox');
const logEl = document.getElementById('log');

const extVersion = (chrome.runtime.getManifest && chrome.runtime.getManifest().version) || '2.37.0';
let scannedLinks = [];
let selectedIndices = new Set();
let collectedUrls = [];
let isCurrentlyRunning = false;
let currentHost = '';

versionPill.textContent = `v${extVersion}`;

function setDrawer(drawer, btn, open) {
  drawer.classList.toggle('open', open);
  btn.classList.toggle('active', open);
}

toggleSettingsBtn.addEventListener('click', () => {
  setDrawer(settingsDrawer, toggleSettingsBtn, !settingsDrawer.classList.contains('open'));
});
toggleResultsBtn.addEventListener('click', () => {
  setDrawer(resultsDrawer, toggleResultsBtn, !resultsDrawer.classList.contains('open'));
});

function switchTab(name) {
  const showOutput = name === 'output';
  tabLinksBtn.classList.toggle('active', !showOutput);
  tabOutputBtn.classList.toggle('active', showOutput);
  tabLinksPanel.classList.toggle('active', !showOutput);
  tabOutputPanel.classList.toggle('active', showOutput);
}
tabLinksBtn.addEventListener('click', () => switchTab('links'));
tabOutputBtn.addEventListener('click', () => switchTab('output'));

function parseExcludedHosts() {
  return excludedHostsInput.value.split(',').map(s => s.trim().toLowerCase()).filter(Boolean);
}

function updateSiteToggleUI() {
  if (!currentHost) {
    currentHostVal.textContent = 'Tarayıcı';
    toggleSiteBtn.disabled = true;
    toggleSiteBtn.textContent = '—';
    toggleSiteBtn.classList.remove('excluded');
    return;
  }
  currentHostVal.textContent = currentHost.replace(/^www\./, '');
  currentHostVal.title = currentHost;
  const hosts = parseExcludedHosts();
  const isExcluded = hosts.some(h => currentHost === h || currentHost.endsWith('.' + h));
  toggleSiteBtn.disabled = false;
  toggleSiteBtn.textContent = isExcluded ? 'Hariç' : 'İzinli';
  toggleSiteBtn.classList.toggle('excluded', isExcluded);
  toggleSiteBtn.title = isExcluded ? `${currentHost} sitesinde yakalamayı aç` : `${currentHost} sitesini hariç tut`;
}

function getShortName(url, idx) {
  try {
    const raw = url.split('#')[1] || url.split('/').pop() || `Link ${idx + 1}`;
    return decodeURIComponent(raw);
  } catch {
    return `Link ${idx + 1}`;
  }
}

function updateConnectionUI(res) {
  const connected = !!(res && (res.agentConnected ?? res.desktopConnected));
  connBadge.className = 'status-pill ' + (connected ? 'ok' : 'err');
  connText.textContent = connected ? 'Bağlı' : 'Kapalı';

  const activeCount = res ? (res.activeCount ?? res.active_count) : null;
  activeCountVal.textContent = connected && typeof activeCount === 'number' ? String(activeCount) : '0';

  let agentVer = null;
  if (res && typeof res.message === 'string') {
    const m = res.message.match(/v(\d+\.\d+\.\d+)/i);
    if (m) agentVer = m[1];
  }

  if (connected) {
    versionSub.textContent = agentVer ? `Agent v${agentVer} hazır` : 'Masaüstü bağlantısı aktif';
    const extMajor = String(extVersion).split('.')[0];
    const agentMajor = agentVer ? String(agentVer).split('.')[0] : null;
    if (agentMajor && agentMajor !== extMajor) {
      versionWarnText.textContent = `Uyumsuz sürüm: Eklenti v${extVersion} • Agent v${agentVer}`;
      versionWarn.classList.add('show');
    } else {
      versionWarn.classList.remove('show');
    }
  } else {
    versionSub.textContent = 'Masaüstü uygulaması kapalı';
    versionWarn.classList.remove('show');
  }
}

function pingNova() {
  connText.textContent = '...';
  chrome.runtime.sendMessage({ action: 'PING_NOVA' }, updateConnectionUI);
}
connBadge.addEventListener('click', pingNova);

function updateSelectionUI() {
  const total = scannedLinks.length;
  const selCount = selectedIndices.size;
  totalCountEl.textContent = `${total} / ${selCount}`;
  totalMiniEl.textContent = `${total}`;
  sendNovaBtn.textContent = `Gönder (${selCount})`;
  sendNovaBtn.disabled = isCurrentlyRunning || selCount === 0;
  startBtn.disabled = isCurrentlyRunning || selCount === 0;
  applyRangeBtn.disabled = isCurrentlyRunning || total === 0;
  selectAllBtn.disabled = isCurrentlyRunning || total === 0;
  clearSelBtn.disabled = isCurrentlyRunning || total === 0;
}

function renderLinkList() {
  if (!scannedLinks.length) {
    linkListEl.innerHTML = '<div style="color:#64748b;padding:10px 6px;text-align:center;">Henüz link taranmadı.</div>';
    updateSelectionUI();
    return;
  }

  linkListEl.innerHTML = '';
  const frag = document.createDocumentFragment();
  scannedLinks.forEach((url, idx) => {
    const label = document.createElement('label');
    label.className = 'link-item';
    label.title = url;

    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = selectedIndices.has(idx);
    cb.disabled = isCurrentlyRunning;
    cb.style.margin = '0';
    cb.style.accentColor = '#38bdf8';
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
    frag.appendChild(label);
  });
  linkListEl.appendChild(frag);
  updateSelectionUI();
}

function renderState(state) {
  if (!state) return;
  isCurrentlyRunning = !!state.running;
  const targetTotal = state.total || selectedIndices.size || 0;
  collectedUrls = Array.isArray(state.collectedUrls) ? state.collectedUrls : [];
  const done = collectedUrls.length;

  progressCountEl.textContent = `${done} / ${targetTotal}`;
  if (state.running) {
    statusTextEl.textContent = 'Linkler çözümleniyor...';
  } else {
    statusTextEl.textContent = autoInterceptToggle.checked
      ? 'İndirmeler NOVA\'ya aktarılır'
      : 'Yakalama duraklatıldı';
  }
  if (typeof (state.agentConnected ?? state.desktopConnected) === 'boolean' && !state.running) {
    const connected = !!(state.agentConnected ?? state.desktopConnected);
    connBadge.className = 'status-pill ' + (connected ? 'ok' : 'err');
    connText.textContent = connected ? 'Bağlı' : 'Kapalı';
  }

  stopBtn.disabled = !state.running;
  scanBtn.disabled = state.running;
  copyBtn.disabled = collectedUrls.length === 0;
  txtBtn.disabled = collectedUrls.length === 0;
  clearUrlsBtn.disabled = collectedUrls.length === 0;
  urlBox.value = collectedUrls.join('\n');

  if (Array.isArray(state.logs)) {
    logEl.innerHTML = '';
    const frag = document.createDocumentFragment();
    state.logs.slice(-60).forEach(item => {
      const div = document.createElement('div');
      div.className = item.type || '';
      div.textContent = item.text;
      frag.appendChild(div);
    });
    logEl.appendChild(frag);
    logEl.scrollTop = logEl.scrollHeight;
  }

  if (isCurrentlyRunning) setDrawer(resultsDrawer, toggleResultsBtn, true);
  renderLinkList();
}

pingNova();

chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
  const tab = tabs && tabs[0];
  if (tab && tab.url && /^https?:/i.test(tab.url)) {
    try { currentHost = new URL(tab.url).hostname.toLowerCase(); } catch {}
  }
  updateSiteToggleUI();
});

chrome.storage.local.get(['novaState', 'novaLinks', 'novaSelected', 'novaFilter', 'novaAutoIntercept', 'novaVideoButton', 'novaMinSizeMb', 'novaExcludedHosts'], (res) => {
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
  const videoBtnOn = res.novaVideoButton !== false;
  videoBtnToggle.checked = videoBtnOn;
  videoBtnText.textContent = videoBtnOn
    ? 'Aktif — videolarda indirme tuşu görünür'
    : 'Kapalı — sayfa içi video tuşları gizli';
  minSizeInput.value = Number(res.novaMinSizeMb || 0);
  if (typeof res.novaExcludedHosts === 'string') excludedHostsInput.value = res.novaExcludedHosts;
  updateSiteToggleUI();

  renderState(res.novaState || {
    total: selectedIndices.size,
    collectedUrls: [],
    running: false,
    logs: []
  });
});

chrome.storage.onChanged.addListener((changes) => {
  if (changes.novaState) renderState(changes.novaState.newValue);
  if (changes.novaVideoButton) {
    const on = changes.novaVideoButton.newValue !== false;
    videoBtnToggle.checked = on;
    videoBtnText.textContent = on
      ? 'Aktif — videolarda indirme tuşu görünür'
      : 'Kapalı — sayfa içi video tuşları gizli';
  }
});

autoInterceptToggle.addEventListener('change', () => {
  chrome.storage.local.set({ novaAutoIntercept: autoInterceptToggle.checked });
  statusTextEl.textContent = autoInterceptToggle.checked
    ? 'İndirmeler NOVA\'ya aktarılır'
    : 'Yakalama duraklatıldı';
});
videoBtnToggle.addEventListener('change', () => {
  const on = videoBtnToggle.checked;
  chrome.storage.local.set({ novaVideoButton: on });
  videoBtnText.textContent = on
    ? 'Aktif — videolarda indirme tuşu görünür'
    : 'Kapalı — sayfa içi video tuşları gizli';
});
minSizeInput.addEventListener('change', () => {
  const v = Math.max(0, Number(minSizeInput.value) || 0);
  minSizeInput.value = v;
  chrome.storage.local.set({ novaMinSizeMb: v });
});
excludedHostsInput.addEventListener('change', () => {
  chrome.storage.local.set({ novaExcludedHosts: excludedHostsInput.value.trim() });
  updateSiteToggleUI();
});
excludedHostsInput.addEventListener('input', updateSiteToggleUI);

toggleSiteBtn.addEventListener('click', () => {
  if (!currentHost) return;
  const hosts = parseExcludedHosts();
  const isExcluded = hosts.some(h => currentHost === h || currentHost.endsWith('.' + h));
  const next = isExcluded
    ? hosts.filter(h => !(currentHost === h || currentHost.endsWith('.' + h)))
    : Array.from(new Set([...hosts, currentHost]));
  excludedHostsInput.value = next.join(', ');
  chrome.storage.local.set({ novaExcludedHosts: excludedHostsInput.value });
  updateSiteToggleUI();
});

filterInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !scanBtn.disabled) scanBtn.click();
});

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
        const fileExtRegex = /\.(rar|zip|7z|tar|gz|xz|bz2|zst|iso|exe|bin|mp4|mkv|webm|mp3|flac|msi|pdf|apk|part)(\?.*|#.*)?$/i;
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

        for (const a of document.querySelectorAll('a[href]')) consider(a.href);
        for (const el of document.querySelectorAll('textarea, pre, code')) {
          const txt = el.value || el.textContent || '';
          const matches = txt.match(/https?:\/\/[^\s"'<>]+/g) || [];
          for (const m of matches) consider(m.replace(/[,;.)]+$/, ''));
        }
        if (urls.length === 0 && fallbackExternal.length > 0) {
          for (const u of fallbackExternal) {
            if (!seen.has(u)) { seen.add(u); urls.push(u); }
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
    setDrawer(resultsDrawer, toggleResultsBtn, true);
    switchTab('links');

    await chrome.storage.local.set({
      novaLinks: scannedLinks,
      novaSelected: Array.from(selectedIndices),
      novaState: {
        total: scannedLinks.length,
        collectedUrls: [],
        running: false,
        status: scannedLinks.length ? `${scannedLinks.length} link bulundu` : 'Link bulunamadı',
        logs: [{ text: `${scannedLinks.length} adet bağlantı bulundu.` }]
      }
    });
  } catch (err) {
    statusTextEl.textContent = 'Tarama hatası';
    logEl.textContent = `Hata: ${err.message}`;
    setDrawer(resultsDrawer, toggleResultsBtn, true);
    switchTab('output');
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
  if (chosen.length) {
    setDrawer(resultsDrawer, toggleResultsBtn, true);
    switchTab('output');
    chrome.runtime.sendMessage({ action: 'START', links: chosen, sendToNova: true });
  }
});

startBtn.addEventListener('click', () => {
  const chosen = getChosenLinks();
  if (chosen.length) {
    setDrawer(resultsDrawer, toggleResultsBtn, true);
    switchTab('output');
    chrome.runtime.sendMessage({ action: 'START', links: chosen, sendToNova: false });
  }
});

stopBtn.addEventListener('click', () => chrome.runtime.sendMessage({ action: 'STOP' }));

copyBtn.addEventListener('click', async () => {
  if (!collectedUrls.length) return;
  try {
    await navigator.clipboard.writeText(collectedUrls.join('\n'));
  } catch {
    urlBox.select();
    document.execCommand('copy');
  }
  const orig = copyBtn.textContent;
  copyBtn.textContent = 'Kopyalandı';
  setTimeout(() => { copyBtn.textContent = orig; }, 1400);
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

clearUrlsBtn.addEventListener('click', () => {
  collectedUrls = [];
  chrome.storage.local.set({
    novaState: {
      total: selectedIndices.size,
      collectedUrls: [],
      running: false,
      status: 'Temizlendi',
      logs: [{ text: 'Liste temizlendi.' }]
    }
  });
});

openNovaBtn.addEventListener('click', () => {
  chrome.runtime.sendMessage({ action: 'OPEN_NOVA' });
});
