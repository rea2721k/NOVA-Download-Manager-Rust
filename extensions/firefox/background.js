import { resolveUrlSmart } from './adapters/providers.js';

const api = globalThis.browser ?? globalThis.chrome;
const NATIVE_HOST_NAME = 'com.nova.downloadmanager';
let shouldStop = false;

async function updateState(patch) {
  const { novaState } = await api.storage.local.get('novaState');
  const next = { ...(novaState || {}), ...patch };
  await api.storage.local.set({ novaState: next });
  return next;
}

async function appendLog(text, type = '') {
  const { novaState } = await api.storage.local.get('novaState');
  const logs = (novaState && Array.isArray(novaState.logs)) ? [...novaState.logs] : [];
  logs.push({ text, type });
  await updateState({ logs: logs.slice(-80) });
}

async function sendNative(payload) {
  try {
    const response = await api.runtime.sendNativeMessage(NATIVE_HOST_NAME, payload);
    return response || { ok: false, accepted: false, agentConnected: false };
  } catch (err) {
    return { ok: false, accepted: false, agentConnected: false, message: err.message };
  }
}

async function checkDesktopStatus() {
  const res = await sendNative({ action: 'ping' });
  await updateState({ agentConnected: !!(res && (res.agentConnected ?? res.desktopConnected)) });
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
      finalStatus = 'NOVA ajanı kapalı';
      await appendLog(`NOVA aktarım hatası: ${bridgeRes?.message || "NOVA arka plan ajanı yanıt vermedi — önce NOVA'yı başlatın."}`, 'err');
    }
  }

  await updateState({ running: false, status: finalStatus });
}

api.runtime.onInstalled.addListener(() => {
  api.contextMenus.create({
    id: 'nova-send-link',
    title: 'NOVA Download Manager ile İndir',
    contexts: ['link']
  });
  api.contextMenus.create({
    id: 'nova-send-page-links',
    title: 'NOVA: Sayfadaki İndirme Linklerini Topla',
    contexts: ['page']
  });
});

api.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === 'nova-send-page-links' && tab?.id) {
    try {
      const results = await api.scripting.executeScript({
        target: { tabId: tab.id },
        func: () => {
          const knownHosts = [
            'fuckingfast.co', 'gofile.io', 'pixeldrain.com', 'mediafire.com', 'buzzheavier.com',
            '1fichier.com', 'mega.nz', 'qiwi.gg', 'vikingfile.com', 'datanodes.to', 'ddownload.com',
            'rapidgator.net', 'uploadhaven.com', 'krakenfiles.com', 'send.cm', 'ranoz.gg', 'akirabox.com',
            'workupload.com', 'filebin.net', 'catbox.moe', 'terabox.com', 'katfile.com', 'nitroflare.com',
            'turbobit.net', 'modsfire.com', 'drive.google.com', 'dropbox.com', 'sourceforge.net'
          ];
          const fileExtRegex = /\.(rar|zip|7z|tar|gz|iso|exe|bin|mp4|mkv|msi|pdf|apk|part)(\?.*|#.*)?$/i;
          const seen = new Set();
          const urls = [];
          const consider = (u) => {
            if (!u || !u.startsWith('http') || seen.has(u)) return;
            const l = u.toLowerCase();
            if (knownHosts.some(h => l.includes(h)) || fileExtRegex.test(l)) {
              seen.add(u);
              urls.push(u);
            }
          };
          document.querySelectorAll('a[href]').forEach(a => consider(a.href));
          document.querySelectorAll('textarea, pre, code').forEach(el => {
            const txt = el.value || el.textContent || '';
            (txt.match(/https?:\/\/[^\s"'<>]+/g) || []).forEach(m => consider(m.replace(/[,;.)]+$/, '')));
          });
          return urls;
        }
      });
      const found = (results && results[0] && results[0].result) || [];
      if (found.length === 1) {
        const cookieHeader = await getCookiesHeader(found[0]);
        await sendNative({ action: 'enqueue', url: found[0], referrer: tab.url || null, cookies: cookieHeader, batchMode: false });
      } else if (found.length > 1) {
        await runFastQueue(found, true);
      }
    } catch {}
    return;
  }
  if (info.menuItemId === 'nova-send-link' && info.linkUrl) {
    const cookieHeader = await getCookiesHeader(info.linkUrl);
    const res = await sendNative({
      action: 'enqueue',
      url: info.linkUrl,
      referrer: tab?.url || null,
      cookies: cookieHeader,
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
    const list = await api.cookies.getAll({ url });
    if (!Array.isArray(list) || list.length === 0) return null;
    return list.map((c) => `${c.name}=${c.value}`).join('; ');
  } catch {
    return null;
  }
}

const bypassUrls = new Set();

function openConfirmPopup(url, fileName, referrer, fileSize) {
  const q = new URLSearchParams({
    url: url || '',
    fileName: fileName || '',
    referrer: referrer || '',
    fileSize: String(fileSize || 0)
  });
  const popupUrl = api.runtime.getURL(`confirm.html?${q.toString()}`);
  api.windows.create({
    url: popupUrl,
    type: 'popup',
    width: 600,
    height: 420
  });
}

api.downloads.onCreated.addListener(async (downloadItem) => {
  const { novaAutoIntercept, novaMinSizeMb, novaExcludedHosts } = await api.storage.local.get(['novaAutoIntercept', 'novaMinSizeMb', 'novaExcludedHosts']);
  if (!novaAutoIntercept) return;
  if (novaExcludedHosts) {
    try {
      const host = new URL(downloadItem.url).hostname.toLowerCase();
      const excluded = novaExcludedHosts.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean);
      if (excluded.some((d) => host === d || host.endsWith('.' + d))) return;
    } catch {}
  }
  const knownSize = downloadItem.totalBytes > 0 ? downloadItem.totalBytes : (downloadItem.fileSize || 0);
  const minBytes = Math.max(0, Number(novaMinSizeMb || 0)) * 1024 * 1024;
  if (minBytes > 0 && knownSize > 0 && knownSize < minBytes) return;

  const targetUrl = downloadItem.url;
  if (!targetUrl || (!targetUrl.startsWith('http://') && !targetUrl.startsWith('https://'))) return;

  if (bypassUrls.has(targetUrl)) {
    bypassUrls.delete(targetUrl);
    return;
  }

  try {
    await api.downloads.cancel(downloadItem.id);
    await api.downloads.erase({ id: downloadItem.id });
  } catch { }

  const rawName = downloadItem.filename ? downloadItem.filename.split(/[/\\]/).pop() : '';
  const size = downloadItem.totalBytes > 0 ? downloadItem.totalBytes : (downloadItem.fileSize || 0);
  openConfirmPopup(targetUrl, rawName, downloadItem.referrer || '', size);
});

api.runtime.onMessage.addListener((msg) => {
  if (!msg) return;

  if (msg.type === 'novaPickFolder') {
    return sendNative({ action: 'pick_folder' });
  }

  if (msg.type === 'novaListFolders') {
    return sendNative({ action: 'list_folders', path: msg.path || null });
  }

  if (msg.type === 'novaConfirmDownload') {
    return (async () => {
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
      return res;
    })();
  }

  if (msg.type === 'novaOpenConfirm' && msg.url) {
    openConfirmPopup(msg.url, '', msg.referrer || '', 0);
    return Promise.resolve({ ok: true });
  }

  if (msg.type === 'novaBypassBrowserDownload') {
    if (msg.url) {
      bypassUrls.add(msg.url);
      api.downloads.download({ url: msg.url });
    }
    return Promise.resolve({ ok: true });
  }

  if (msg.action === 'START' && Array.isArray(msg.links)) {
    runFastQueue(msg.links, !!msg.sendToNova);
    return Promise.resolve({ ok: true });
  }
  if (msg.action === 'STOP') {
    shouldStop = true;
    return Promise.resolve({ ok: true });
  }
  if (msg.action === 'PING_NOVA') {
    return checkDesktopStatus();
  }
  if (msg.action === 'OPEN_NOVA') {
    return sendNative({ action: 'show_ui' });
  }
  if (msg.action === 'SEND_COLLECTED_TO_NOVA' && Array.isArray(msg.urls)) {
    return sendNative({ action: 'enqueue_batch', urls: msg.urls, batchMode: true });
  }
});
