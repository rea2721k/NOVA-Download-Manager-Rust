// NOVA Download Manager - Floating Media Grabber
(() => {
  if (window.__novaMediaInjected) return;
  window.__novaMediaInjected = true;

  const api = typeof browser !== 'undefined' ? browser : chrome;
  const dismissed = new WeakSet();

  function pickVideoUrl(video) {
    const candidates = [];
    if (video.currentSrc) candidates.push(video.currentSrc);
    if (video.src) candidates.push(video.src);
    video.querySelectorAll('source').forEach((s) => {
      if (s.src) candidates.push(s.src);
    });
    return candidates.find((u) => /^https?:\/\//i.test(u)) || null;
  }

  function attachButton(video) {
    if (dismissed.has(video) || video.dataset.novaBtn === '1') return;
    const url = pickVideoUrl(video);
    if (!url) return;
    const rect = video.getBoundingClientRect();
    if (rect.width < 220 || rect.height < 130) return;

    video.dataset.novaBtn = '1';
    const host = document.createElement('div');
    host.style.cssText = [
      'position:fixed',
      'z-index:2147483647',
      'display:flex',
      'align-items:center',
      'gap:6px',
      'padding:5px 10px',
      'border-radius:8px',
      'background:rgba(10,15,28,0.92)',
      'border:1px solid #00e5ff',
      'box-shadow:0 6px 18px rgba(0,0,0,0.45)',
      'color:#f3f6fc',
      'font-family:Segoe UI,system-ui,sans-serif',
      'font-size:12px',
      'font-weight:600',
      'cursor:pointer',
      'user-select:none',
      'backdrop-filter:blur(6px)'
    ].join(';');

    const dlSpan = document.createElement('span');
    dlSpan.textContent = '⬇ NOVA ile İndir';
    dlSpan.style.color = '#00e5ff';
    dlSpan.addEventListener('click', (e) => {
      e.stopPropagation();
      const latestUrl = pickVideoUrl(video) || url;
      api.runtime.sendMessage({
        type: 'novaOpenConfirm',
        url: latestUrl,
        referrer: location.href
      });
    });

    const closeSpan = document.createElement('span');
    closeSpan.textContent = '✕';
    closeSpan.style.cssText = 'color:#94a3b8;margin-left:4px;font-size:11px;';
    closeSpan.addEventListener('click', (e) => {
      e.stopPropagation();
      dismissed.add(video);
      host.remove();
    });

    host.appendChild(dlSpan);
    host.appendChild(closeSpan);
    document.body.appendChild(host);

    const reposition = () => {
      if (!document.contains(video)) {
        host.remove();
        return;
      }
      const r = video.getBoundingClientRect();
      if (r.width < 220 || r.height < 130 || r.bottom < 0 || r.top > window.innerHeight) {
        host.style.display = 'none';
      } else {
        host.style.display = 'flex';
        host.style.top = Math.max(8, r.top + 10) + 'px';
        host.style.left = Math.max(8, r.right - host.offsetWidth - 12) + 'px';
      }
    };
    reposition();
    window.addEventListener('scroll', reposition, { passive: true });
    window.addEventListener('resize', reposition, { passive: true });
    const repoTimer = setInterval(() => {
      if (!document.contains(video) || !document.contains(host)) {
        clearInterval(repoTimer);
        window.removeEventListener('scroll', reposition);
        window.removeEventListener('resize', reposition);
        return;
      }
      reposition();
    }, 1500);
  }

  function scanVideos() {
    document.querySelectorAll('video').forEach(attachButton);
  }


  function scanProtectorLinks() {
    const h = location.hostname.toLowerCase();
    const isMirrorOrPaste = h.includes('keeplinks.') || h.includes('filecrypt.') || h.includes('rentry.') || h.includes('paste.ee') || h.includes('pastebin.com') || h.includes('justpaste.it');
    if (!isMirrorOrPaste) return;
    if (document.getElementById('nova-protector-bar')) return;

    const knownHosts = [
      'fuckingfast.co', 'gofile.io', 'pixeldrain.com', 'mediafire.com', 'buzzheavier.com',
      '1fichier.com', 'mega.nz', 'qiwi.gg', 'vikingfile.com', 'datanodes.to', 'ddownload.com',
      'rapidgator.net', 'uploadhaven.com', 'krakenfiles.com', 'send.cm', 'ranoz.gg', 'akirabox.com',
      'workupload.com', 'filebin.net', 'catbox.moe', 'terabox.com', 'katfile.com', 'nitroflare.com',
      'turbobit.net', 'modsfire.com', 'drive.google.com', 'dropbox.com', 'fikper.com', 'hexload.com',
      'usersdrive.com', 'uploady.io', 'bowfile.com', 'mirrored.to', 'multiup.io'
    ];
    const fileExtRegex = /\.(rar|zip|7z|tar|gz|iso|exe|bin|mp4|mkv|msi|pdf|apk|part)(\?.*|#.*)?$/i;
    const seen = new Set();
    const links = [];
    const consider = (u) => {
      if (!u || !u.startsWith('http') || seen.has(u)) return;
      const l = u.toLowerCase();
      if (l.includes('keeplinks.') || l.includes('filecrypt.')) return;
      if (knownHosts.some(kh => l.includes(kh)) || fileExtRegex.test(l)) {
        seen.add(u);
        links.push(u);
      }
    };

    document.querySelectorAll('a[href]').forEach(a => consider(a.href));
    document.querySelectorAll('textarea, pre, code').forEach(el => {
      const txt = el.value || el.textContent || '';
      (txt.match(/https?:\/\/[^\s"'<>]+/g) || []).forEach(m => consider(m.replace(/[,;.)]+$/, '')));
    });

    if (!links.length) return;

    const bar = document.createElement('div');
    bar.id = 'nova-protector-bar';
    bar.style.cssText = [
      'position:fixed',
      'top:14px',
      'right:14px',
      'z-index:2147483647',
      'display:flex',
      'align-items:center',
      'gap:10px',
      'padding:9px 14px',
      'border-radius:10px',
      'background:rgba(10,15,28,0.95)',
      'border:1px solid #00e5ff',
      'box-shadow:0 8px 24px rgba(0,0,0,0.55)',
      'color:#f3f6fc',
      'font-family:Segoe UI,system-ui,sans-serif',
      'font-size:13px',
      'font-weight:600',
      'cursor:pointer',
      'user-select:none'
    ].join(';');

    const btn = document.createElement('span');
    btn.textContent = `⬇ NOVA: Tüm Linkleri İndir (${links.length})`;
    btn.style.color = '#00e5ff';
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      btn.textContent = "⏳ NOVA'ya Aktarılıyor...";
      api.runtime.sendMessage({ action: 'START', links, sendToNova: true });
      setTimeout(() => { btn.textContent = `✓ Aktarıldı (${links.length})`; }, 700);
    });

    const closeBtn = document.createElement('span');
    closeBtn.textContent = '✕';
    closeBtn.style.cssText = 'color:#94a3b8;font-size:12px;margin-left:2px;';
    closeBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      bar.remove();
    });

    bar.appendChild(btn);
    bar.appendChild(closeBtn);
    document.body.appendChild(bar);
  }

  scanVideos();
  scanProtectorLinks();
  const obs = new MutationObserver(() => {
    scanVideos();
    scanProtectorLinks();
  });
  obs.observe(document.documentElement, { childList: true, subtree: true });
})();
