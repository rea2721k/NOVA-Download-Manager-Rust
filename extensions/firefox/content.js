// NOVA Download Manager - Floating Media & X/Twitter Video Grabber
(() => {
  if (window.__novaMediaInjected) return;
  window.__novaMediaInjected = true;

  const api = typeof browser !== 'undefined' ? browser : chrome;
  const dismissed = new WeakSet();
  const isTwitterHost = /(^|\.)(twitter\.com|x\.com)$/i.test(location.hostname);
  let videoBtnEnabled = true;

  function pickVideoUrl(video) {
    const candidates = [];
    if (video.currentSrc) candidates.push(video.currentSrc);
    if (video.src) candidates.push(video.src);
    video.querySelectorAll('source').forEach((s) => {
      if (s.src) candidates.push(s.src);
    });
    return candidates.find((u) => /^https?:\/\//i.test(u)) || null;
  }

  function extractTweetUrl(article) {
    if (article) {
      const timeEl = article.querySelector('a[href*="/status/"] time');
      if (timeEl && timeEl.parentElement && timeEl.parentElement.href) {
        return timeEl.parentElement.href.split('?')[0];
      }
      const statusLink = article.querySelector('a[href*="/status/"]');
      if (statusLink && statusLink.href) {
        return statusLink.href.split('?')[0];
      }
    }
    if (/\/status\/\d+/i.test(location.pathname)) {
      return location.href.split('?')[0];
    }
    return location.href;
  }

  function removeAllVideoButtons() {
    document.querySelectorAll('[data-nova-overlay="video"]').forEach((el) => el.remove());
    document.querySelectorAll('[data-nova-overlay="x-video"]').forEach((el) => el.remove());
    document.querySelectorAll('video[data-nova-btn]').forEach((v) => {
      delete v.dataset.novaBtn;
    });
    document.querySelectorAll('[data-nova-x-btn]').forEach((el) => {
      delete el.dataset.novaXBtn;
    });
  }

  function attachTwitterButton(article) {
    if (!videoBtnEnabled || !article || dismissed.has(article)) return;
    if (article.dataset.novaXBtn === '1') return;

    const video = article.querySelector('video');
    if (!video) return;

    const container =
      article.querySelector('[data-testid="videoPlayer"]') ||
      article.querySelector('[data-testid="videoComponent"]') ||
      video.parentElement;
    if (!container) return;

    article.dataset.novaXBtn = '1';
    if (getComputedStyle(container).position === 'static') {
      container.style.position = 'relative';
    }

    const btn = document.createElement('button');
    btn.type = 'button';
    btn.dataset.novaOverlay = 'x-video';
    btn.style.cssText = [
      'position:absolute',
      'top:10px',
      'right:10px',
      'z-index:2147483000',
      'display:inline-flex',
      'align-items:center',
      'gap:5px',
      'padding:5px 10px',
      'border-radius:999px',
      'background:rgba(10,15,28,0.88)',
      'border:1px solid rgba(56,189,248,0.65)',
      'box-shadow:0 4px 14px rgba(0,0,0,0.45)',
      'color:#e0f2fe',
      'font-family:Segoe UI,system-ui,sans-serif',
      'font-size:11.5px',
      'font-weight:700',
      'line-height:1',
      'cursor:pointer',
      'user-select:none',
      'backdrop-filter:blur(6px)',
      'transition:all 0.15s ease'
    ].join(';');
    btn.textContent = '↓ NOVA';
    btn.title = 'Bu X / Twitter videosunu NOVA ile indir';

    btn.addEventListener('mouseenter', () => {
      btn.style.background = 'rgba(14,165,233,0.95)';
      btn.style.color = '#ffffff';
      btn.style.borderColor = '#bae6fd';
    });
    btn.addEventListener('mouseleave', () => {
      btn.style.background = 'rgba(10,15,28,0.88)';
      btn.style.color = '#e0f2fe';
      btn.style.borderColor = 'rgba(56,189,248,0.65)';
    });

    btn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      const directUrl = pickVideoUrl(video);
      const targetUrl = directUrl || extractTweetUrl(article);
      btn.textContent = '⏳ Gönderiliyor...';
      api.runtime.sendMessage({
        type: 'novaOpenConfirm',
        url: targetUrl,
        referrer: location.href
      });
      setTimeout(() => {
        if (document.contains(btn)) btn.textContent = '✓ NOVA';
      }, 450);
      setTimeout(() => {
        if (document.contains(btn)) btn.textContent = '↓ NOVA';
      }, 2200);
    });

    container.appendChild(btn);
  }

  function scanTwitterVideos() {
    if (!isTwitterHost || !videoBtnEnabled) return;
    document.querySelectorAll('article[data-testid="tweet"]').forEach(attachTwitterButton);
  }

  function attachButton(video) {
    if (!videoBtnEnabled) return;
    if (isTwitterHost && video.closest('article[data-testid="tweet"]')) return;
    if (dismissed.has(video) || video.dataset.novaBtn === '1') return;
    const url = pickVideoUrl(video);
    if (!url) return;
    const rect = video.getBoundingClientRect();
    if (rect.width < 220 || rect.height < 130) return;

    video.dataset.novaBtn = '1';
    const host = document.createElement('div');
    host.dataset.novaOverlay = 'video';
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
      if (!videoBtnEnabled || !document.contains(video)) {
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
      if (!videoBtnEnabled || !document.contains(video) || !document.contains(host)) {
        clearInterval(repoTimer);
        window.removeEventListener('scroll', reposition);
        window.removeEventListener('resize', reposition);
        return;
      }
      reposition();
    }, 1500);
  }

  function scanVideos() {
    if (!videoBtnEnabled) return;
    document.querySelectorAll('video').forEach(attachButton);
    if (isTwitterHost) scanTwitterVideos();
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

  function startObserver() {
    scanVideos();
    scanProtectorLinks();
    const obs = new MutationObserver(() => {
      if (videoBtnEnabled) scanVideos();
      scanProtectorLinks();
    });
    obs.observe(document.documentElement, { childList: true, subtree: true });
  }

  if (api && api.storage && api.storage.local) {
    api.storage.local.get(['novaVideoButton'], (res) => {
      videoBtnEnabled = res ? res.novaVideoButton !== false : true;
      startObserver();
    });
    api.storage.onChanged.addListener((changes) => {
      if (changes.novaVideoButton) {
        videoBtnEnabled = changes.novaVideoButton.newValue !== false;
        if (videoBtnEnabled) {
          scanVideos();
        } else {
          removeAllVideoButtons();
        }
      }
    });
  } else {
    startObserver();
  }
})();
