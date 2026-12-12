import { resolveUrlSmart } from './adapters/providers.js';

const NATIVE_HOST_NAME = 'com.nova.downloadmanager';
let shouldStop = false;

async function updateState(patch) {
  const { novaState } = await chrome.storage.local.get('novaState');
  const next = { ...(novaState || {}), ...patch };
  await chrome.storage.local.set({ novaState: next });
  return next;
}

async function appendLog(text, type = '') {
  const { novaState } = await chrome.storage.local.get('novaState');
  const logs = (novaState && Array.isArray(novaState.logs)) ? [...novaState.logs] : [];
  logs.push({ text, type });
  await updateState({ logs: logs.slice(-80) });
}

function sendNative(payload) {
  return new Promise((resolve) => {
    try {
      chrome.runtime.sendNativeMessage(NATIVE_HOST_NAME, payload, (response) => {
        if (chrome.runtime.lastError) {
          resolve({
            ok: false,
            accepted: false,
            agentConnected: false,
            message: chrome.runtime.lastError.message
          });
        } else {
          resolve(response || { ok: false, accepted: false, agentConnected: false });
        }
      });
    } catch (err) {
      resolve({ ok: false, accepted: false, agentConnected: false, message: err.message });
    }
  });
}

async function checkDesktopStatus() {
  const res = await sendNative({ action: 'ping' });
  const connected = !!(res && (res.agentConnected ?? res.desktopConnected));
  await updateState({ agentConnected: connected });
  return res;
}

async function runFastQueue(links, sendToNova = false) {
  shouldStop = false;
  const results = new Array(links.length).fill(null);
  const CONCURRENCY = 5;
  let nextIndex = 0;

  await updateState({
    total: links.length,
    collectedUrls: [],
    running: true,
    status: 'Çözümleniyor...'
  });

  async function worker() {
    while (!shouldStop) {
      const idx = nextIndex++;
      if (idx >= links.length) break;

      const url = links[idx];
      let shortName;
      try {
        shortName = decodeURIComponent(url.split('#')[1] || url.split('/').pop() || `Link ${idx + 1}`);
      } catch {
        shortName = `Link ${idx + 1}`;
      }

      try {
        const res = await resolveUrlSmart(url);
        results[idx] = res.urls;
        const flat = results.filter(Boolean).flat();
        await updateState({ collectedUrls: flat });
        await appendLog(`[${idx + 1}/${links.length}] ${res.provider} (${res.urls.length}): ${shortName}`, 'ok');
      } catch (err) {
        await appendLog(`[${idx + 1}/${links.length}] Hata (${shortName}): ${err.message}`, 'err');
      }
    }
  }

  const workers = Array.from({ length: Math.min(CONCURRENCY, links.length) }, () => worker());
  await Promise.all(workers);

  const collected = results.filter(Boolean).flat();
  let finalStatus = shouldStop ? 'Durduruldu' : 'Tamamlandı';

  if (sendToNova && collected.length > 0 && !shouldStop) {
    const bridgeRes = await sendNative({
      action: 'enqueue_batch',
      urls: collected,
      batchMode: true
    });
    if (bridgeRes && bridgeRes.accepted) {
      finalStatus = `NOVA'ya aktarıldı (${bridgeRes.queuedCount})`;
      await appendLog(`NOVA Batch kuyruğuna ${bridgeRes.queuedCount} bağlantı eklendi.`, 'ok');
    } else {
      await appendLog(`NOVA aktarım hatası: ${bridgeRes?.message || 'Bağlantı yok'}`, 'err');
    }
  }

  await updateState({
    running: false,
    status: finalStatus
  });
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: 'nova-send-link',
    title: 'NOVA Download Manager ile İndir',
    contexts: ['link']
  });
  chrome.storage.local.get(['novaAutoIntercept'], (res) => {
    if (typeof res.novaAutoIntercept !== 'boolean') {
      chrome.storage.local.set({ novaAutoIntercept: true });
    }
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === 'nova-send-link' && info.linkUrl) {
    const res = await sendNative({
      action: 'enqueue',
      url: info.linkUrl,
      referrer: tab?.url || null,
      batchMode: false
    });
    await appendLog(
      res.accepted ? `NOVA'ya gönderildi: ${info.linkUrl}` : `NOVA hatası: ${res.message || 'Bağlantı yok'}`,
      res.accepted ? 'ok' : 'err'
    );
  }
});


async function getCookiesHeader(url) {
  try {
    const list = await chrome.cookies.getAll({ url });
    if (!Array.isArray(list) || list.length === 0) return null;
    return list.map((c) => `${c.name}=${c.value}`).join('; ');
  } catch {
    return null;
  }
}

const bypassUrls = new Set();
const interceptedIds = new Set();
const cachedSettings = {
  loaded: false,
  novaAutoIntercept: true,
  novaMinSizeMb: 0,
  novaExcludedHosts: ''
};

function loadCachedSettings() {
  return new Promise((resolve) => {
    chrome.storage.local.get(
      ['novaAutoIntercept', 'novaMinSizeMb', 'novaExcludedHosts'],
      (res) => {
        cachedSettings.loaded = true;
        cachedSettings.novaAutoIntercept =
          typeof res.novaAutoIntercept === 'boolean' ? res.novaAutoIntercept : true;
        cachedSettings.novaMinSizeMb = Number(res.novaMinSizeMb || 0);
        cachedSettings.novaExcludedHosts = res.novaExcludedHosts || '';
        resolve(cachedSettings);
      }
    );
  });
}

loadCachedSettings();

chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== 'local') return;
  if (changes.novaAutoIntercept) {
    cachedSettings.novaAutoIntercept = !!changes.novaAutoIntercept.newValue;
  }
  if (changes.novaMinSizeMb) {
    cachedSettings.novaMinSizeMb = Number(changes.novaMinSizeMb.newValue || 0);
  }
  if (changes.novaExcludedHosts) {
    cachedSettings.novaExcludedHosts = changes.novaExcludedHosts.newValue || '';
  }
  cachedSettings.loaded = true;
});

function openConfirmPopup(url, fileName, referrer, fileSize) {
  const q = new URLSearchParams({
    url: url || '',
    fileName: fileName || '',
    referrer: referrer || '',
    fileSize: String(fileSize || 0)
  });
  const popupUrl = chrome.runtime.getURL(`confirm.html?${q.toString()}`);
  chrome.windows.create({
    url: popupUrl,
    type: 'popup',
    width: 600,
    height: 410,
    focused: true
  });
}

function shouldInterceptItem(downloadItem) {
  if (!cachedSettings.novaAutoIntercept) return false;
  const targetUrl = downloadItem.finalUrl || downloadItem.url;
  if (!targetUrl || (!targetUrl.startsWith('http://') && !targetUrl.startsWith('https://'))) {
    return false;
  }
  if (bypassUrls.has(targetUrl)) {
    bypassUrls.delete(targetUrl);
    return false;
  }
  if (cachedSettings.novaExcludedHosts) {
    try {
      const host = new URL(targetUrl).hostname.toLowerCase();
      const excluded = cachedSettings.novaExcludedHosts
        .split(',')
        .map((s) => s.trim().toLowerCase())
        .filter(Boolean);
      if (excluded.some((d) => host === d || host.endsWith('.' + d))) return false;
    } catch {}
  }
  const knownSize = downloadItem.totalBytes > 0 ? downloadItem.totalBytes : (downloadItem.fileSize || 0);
  const minBytes = Math.max(0, Number(cachedSettings.novaMinSizeMb || 0)) * 1024 * 1024;
  if (minBytes > 0 && knownSize > 0 && knownSize < minBytes) return false;
  return true;
}

function suppressChromeUiBriefly() {
  try {
    if (chrome.downloads.setUiOptions) {
      chrome.downloads.setUiOptions({ enabled: false }, () => {
        void chrome.runtime.lastError;
      });
      setTimeout(() => {
        chrome.downloads.setUiOptions({ enabled: true }, () => {
          void chrome.runtime.lastError;
        });
      }, 2000);
    }
  } catch {}
}

function cancelAndOpenPopup(downloadItem) {
  if (interceptedIds.has(downloadItem.id)) return;
  interceptedIds.add(downloadItem.id);
  setTimeout(() => interceptedIds.delete(downloadItem.id), 15000);

  suppressChromeUiBriefly();
  try {
    chrome.downloads.cancel(downloadItem.id, () => {
      void chrome.runtime.lastError;
      chrome.downloads.erase({ id: downloadItem.id }, () => {
        void chrome.runtime.lastError;
      });
    });
  } catch {}

  const targetUrl = downloadItem.finalUrl || downloadItem.url;
  const rawName = downloadItem.filename ? downloadItem.filename.split(/[/\\]/).pop() : '';
  const size = downloadItem.totalBytes > 0 ? downloadItem.totalBytes : (downloadItem.fileSize || 0);
  openConfirmPopup(targetUrl, rawName, downloadItem.referrer || '', size);
}

// Synchronous listener so Chrome pauses before showing its own download bubble/window
chrome.downloads.onDeterminingFilename.addListener((downloadItem, suggest) => {
  const targetUrl = downloadItem.finalUrl || downloadItem.url;
  if (!targetUrl || (!targetUrl.startsWith('http://') && !targetUrl.startsWith('https://'))) {
    return false;
  }

  if (cachedSettings.loaded) {
    if (!shouldInterceptItem(downloadItem)) {
      suggest();
      return false;
    }
    cancelAndOpenPopup(downloadItem);
    return true;
  }

  loadCachedSettings().then(() => {
    if (!shouldInterceptItem(downloadItem)) {
      try { suggest(); } catch {}
      return;
    }
    cancelAndOpenPopup(downloadItem);
  });
  return true;
});

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg) return;

  if (msg.type === 'novaPickFolder') {
    sendNative({ action: 'pick_folder' }).then(sendResponse);
    return true;
  }

  if (msg.type === 'novaListFolders') {
    sendNative({ action: 'list_folders', path: msg.path || null }).then(sendResponse);
    return true;
  }

  if (msg.type === 'novaConfirmDownload') {
    (async () => {
      const cookieHeader = await getCookiesHeader(msg.url);
      const res = await sendNative({
        action: 'enqueue',
        url: msg.url,
        fileName: msg.fileName || null,
        destinationDir: msg.destinationDir || null,
        connections: msg.connections || 32,
        autoStart: msg.autoStart !== false,
        referrer: msg.referrer || null,
        cookies: cookieHeader,
        batchMode: false
      });
      await appendLog(
        res.accepted ? `NOVA'ya eklendi: ${msg.fileName || msg.url}` : `NOVA hatası: ${res.message || 'Bağlantı yok'}`,
        res.accepted ? 'ok' : 'err'
      );
      sendResponse(res);
    })();
    return true;
  }

  if (msg.type === 'novaOpenConfirm' && msg.url) {
    openConfirmPopup(msg.url, '', msg.referrer || '', 0);
    sendResponse({ ok: true });
    return;
  }

  if (msg.type === 'novaBypassBrowserDownload') {
    if (msg.url) {
      bypassUrls.add(msg.url);
      chrome.downloads.download({ url: msg.url });
    }
    sendResponse({ ok: true });
    return;
  }

  if (msg.action === 'START' && Array.isArray(msg.links)) {
    runFastQueue(msg.links, !!msg.sendToNova);
    sendResponse({ ok: true });
    return;
  }
  if (msg.action === 'STOP') {
    shouldStop = true;
    sendResponse({ ok: true });
    return;
  }
  if (msg.action === 'PING_NOVA') {
    checkDesktopStatus().then(sendResponse);
    return true;
  }
  if (msg.action === 'OPEN_NOVA') {
    sendNative({ action: 'show_ui' }).then(sendResponse);
    return true;
  }
  if (msg.action === 'SEND_COLLECTED_TO_NOVA' && Array.isArray(msg.urls)) {
    sendNative({ action: 'enqueue_batch', urls: msg.urls, batchMode: true }).then(sendResponse);
    return true;
  }
});
