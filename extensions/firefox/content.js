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
    setInterval(reposition, 1500);
  }

  function scanVideos() {
    document.querySelectorAll('video').forEach(attachButton);
  }

  scanVideos();
  const obs = new MutationObserver(() => scanVideos());
  obs.observe(document.documentElement, { childList: true, subtree: true });
})();
