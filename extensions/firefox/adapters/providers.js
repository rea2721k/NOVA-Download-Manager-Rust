// Modular provider adapters for NOVA Link Collector (Chromium & Firefox)

export const DIRECT_FILE_EXT = /\.(rar|zip|7z|tar|gz|iso|exe|bin|mp4|mkv|msi|pdf|apk)(\?.*|#.*)?$/i;
export const KNOWN_HOSTS = [
  'fuckingfast.co',
  'gofile.io',
  'pixeldrain.com',
  'mediafire.com',
  'buzzheavier.com'
];

let gofileTokenCache = null;

export function filterLinksFromList(hrefs, filterText = '') {
  const seen = new Set();
  const urls = [];
  const tokens = filterText
    ? filterText.split(',').map(t => t.trim().toLowerCase()).filter(Boolean)
    : [];

  for (const href of hrefs) {
    if (!href || !href.startsWith('http') || seen.has(href)) continue;
    const lower = href.toLowerCase();
    const match = tokens.length > 0
      ? tokens.some(t => lower.includes(t))
      : (KNOWN_HOSTS.some(h => lower.includes(h)) || DIRECT_FILE_EXT.test(lower));

    if (match) {
      seen.add(href);
      urls.push(href);
    }
  }
  return urls;
}

export async function resolveFuckingFast(pageUrl, fetchImpl = fetch) {
  const getResp = await fetchImpl(pageUrl, { method: 'GET', credentials: 'include' });
  if (!getResp.ok) {
    if (getResp.status === 403) throw new Error('403 Cloudflare/Turnstile engeli');
    throw new Error(`HTTP ${getResp.status}`);
  }
  const html = await getResp.text();

  const inlineMatch = html.match(/https:\/\/(?:dl\.)?fuckingfast\.co\/dl\/[^\s"'<>\\]+/);
  if (inlineMatch) return { provider: 'FuckingFast', urls: [inlineMatch[0]] };

  const hxMatch = html.match(/hx-post=["']([^"']+)["']/i);
  let postPath = hxMatch ? hxMatch[1] : null;
  if (!postPath) {
    const idMatch = new URL(pageUrl).pathname.match(/^\/([a-zA-Z0-9_-]+)/);
    if (idMatch) postPath = `/f/${idMatch[1]}/go`;
  }
  if (!postPath) throw new Error('Endpoint bulunamadı');

  const postUrl = new URL(postPath, 'https://fuckingfast.co').href;
  const controller = new AbortController();
  const postResp = await fetchImpl(postUrl, {
    method: 'POST',
    credentials: 'include',
    signal: controller.signal,
    headers: {
      'HX-Request': 'true',
      'Referer': pageUrl,
      'Origin': 'https://fuckingfast.co'
    }
  });

  const hxRedirect = postResp.headers.get('HX-Redirect') || postResp.headers.get('HX-Location');
  if (hxRedirect) {
    controller.abort();
    const target = hxRedirect.startsWith('http') ? hxRedirect : new URL(hxRedirect, 'https://fuckingfast.co').href;
    return { provider: 'FuckingFast', urls: [target] };
  }

  if (postResp.url && postResp.url.includes('/dl/')) {
    const finalUrl = postResp.url;
    controller.abort();
    return { provider: 'FuckingFast', urls: [finalUrl] };
  }

  if (!postResp.ok) {
    controller.abort();
    if (postResp.status === 403) throw new Error('403 Cloudflare/Turnstile engeli');
    throw new Error(`POST HTTP ${postResp.status}`);
  }

  const bodyText = await postResp.text();
  const bodyMatch = bodyText.match(/https:\/\/(?:dl\.)?fuckingfast\.co\/dl\/[^\s"'<>\\]+/);
  if (bodyMatch) return { provider: 'FuckingFast', urls: [bodyMatch[0]] };
  throw new Error('Direct URL bulunamadı');
}

async function getGofileToken(fetchImpl = fetch, forceRefresh = false) {
  if (!forceRefresh && gofileTokenCache) return gofileTokenCache;
  const resp = await fetchImpl('https://api.gofile.io/accounts', { method: 'POST' });
  const data = await resp.json();
  if (data && data.status === 'ok' && data.data && data.data.token) {
    gofileTokenCache = data.data.token;
    return gofileTokenCache;
  }
  throw new Error('Gofile token alınamadı');
}

export async function resolveGofile(pageUrl, fetchImpl = fetch) {
  const match = new URL(pageUrl).pathname.match(/\/d\/([a-zA-Z0-9_-]+)/);
  if (!match) throw new Error('Geçersiz Gofile linki');
  const contentId = match[1];
  let token = await getGofileToken(fetchImpl, false);

  let resp = await fetchImpl(`https://api.gofile.io/contents/${contentId}?wt=4fd6sg89d7s6`, {
    headers: { 'Authorization': `Bearer ${token}` }
  });
  if (resp.status === 401 || resp.status === 403) {
    token = await getGofileToken(fetchImpl, true);
    resp = await fetchImpl(`https://api.gofile.io/contents/${contentId}?wt=4fd6sg89d7s6`, {
      headers: { 'Authorization': `Bearer ${token}` }
    });
  }

  const data = await resp.json();
  if (!data || data.status !== 'ok' || !data.data || !data.data.children) {
    throw new Error('Gofile içerik okunamadı');
  }

  const urls = [];
  for (const child of Object.values(data.data.children)) {
    if (child && child.link) urls.push(child.link);
  }
  if (!urls.length) throw new Error('Gofile klasörü boş');
  return { provider: 'Gofile', urls };
}

export async function resolvePixeldrain(pageUrl, fetchImpl = fetch) {
  const u = new URL(pageUrl);
  const fileMatch = u.pathname.match(/^\/u\/([a-zA-Z0-9_-]+)/);
  if (fileMatch) {
    return { provider: 'Pixeldrain', urls: [`https://pixeldrain.com/api/file/${fileMatch[1]}?download`] };
  }
  const listMatch = u.pathname.match(/^\/l\/([a-zA-Z0-9_-]+)/);
  if (listMatch) {
    const resp = await fetchImpl(`https://pixeldrain.com/api/list/${listMatch[1]}`);
    const data = await resp.json();
    if (data && Array.isArray(data.files) && data.files.length) {
      return {
        provider: 'Pixeldrain',
        urls: data.files.map(f => `https://pixeldrain.com/api/file/${f.id}?download`)
      };
    }
  }
  throw new Error('Pixeldrain ID bulunamadı');
}

export async function resolveGeneric(pageUrl, fetchImpl = fetch) {
  const controller = new AbortController();
  const resp = await fetchImpl(pageUrl, {
    method: 'GET',
    credentials: 'include',
    signal: controller.signal
  });

  const contentType = (resp.headers.get('content-type') || '').toLowerCase();
  const contentDisp = (resp.headers.get('content-disposition') || '').toLowerCase();

  if (contentDisp.includes('attachment') || (!contentType.includes('text/html') && !contentType.includes('json'))) {
    const finalUrl = resp.url || pageUrl;
    controller.abort();
    return { provider: 'Generic', urls: [finalUrl] };
  }

  if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
  const html = await resp.text();

  const patterns = [
    /href=["'](https?:\/\/download[^"']+)["']/i,
    /id=["']downloadButton["'][^>]*href=["']([^"']+)["']/i,
    /href=["']([^"']+)["'][^>]*id=["']downloadButton["']/i,
    /hx-get=["']([^"']+)["']/i,
    /href=["'](https?:\/\/[^"']+\.(?:rar|zip|7z|iso|exe|mp4|mkv)(?:\?[^"']*)?)["']/i
  ];

  for (const re of patterns) {
    const m = html.match(re);
    if (m && m[1]) {
      return { provider: 'GenericHTML', urls: [new URL(m[1], pageUrl).href] };
    }
  }

  throw new Error('Sayfada doğrudan link bulunamadı');
}

export async function resolveUrlSmart(url, fetchImpl = fetch) {
  const lower = url.toLowerCase();
  if (lower.includes('fuckingfast.co') && !lower.includes('dl.fuckingfast.co')) {
    return await resolveFuckingFast(url, fetchImpl);
  }
  if (lower.includes('gofile.io/d/')) {
    return await resolveGofile(url, fetchImpl);
  }
  if (lower.includes('pixeldrain.com/')) {
    return await resolvePixeldrain(url, fetchImpl);
  }
  if (DIRECT_FILE_EXT.test(lower) && !lower.includes('mediafire.com') && !lower.includes('buzzheavier.com')) {
    return { provider: 'DirectFile', urls: [url] };
  }
  return await resolveGeneric(url, fetchImpl);
}
