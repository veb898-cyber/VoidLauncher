import { marked } from 'marked';
import DOMPurify from 'dompurify';
import { invoke } from '@tauri-apps/api/core';

// Shared description renderer for Modrinth / CurseForge project pages.
//
// Modrinth bodies are CommonMark with GFM extensions (tables, strikethrough,
// autolink literals); CurseForge bodies arrive as HTML and are normalized to
// markdown before parsing. `marked` covers everything the platforms emit:
// bare URLs become links, [![img](src)](href) badges stay clickable, empty-alt
// images render. Output is sanitized with a strict allowlist.

export type MdSource = string | undefined;

const SAFE_LINK_PROTOCOLS = new Set(['http:', 'https:']);

// Inline images are display-only. Keep the common raster formats; SVG data
// URLs are deliberately excluded because the same data URL type must never be
// reusable as a standalone document through a navigation attribute.
const SAFE_INLINE_IMAGE_DATA = /^data:image\/(?:apng|avif|bmp|gif|jpe?g|png|webp|x-icon)(?:;[^,]*)?,/i;

// Remote page assets are fetched by the backend and must be confirmed raster
// bytes. This list intentionally matches the Rust page-asset MIME policy and
// is narrower than the inline data-URL allowlist above.
const BACKEND_RASTER_DATA = /^data:image\/(?:png|jpeg|gif|webp);base64$/;
const BACKEND_RASTER_MAX_BYTES = 10 * 1024 * 1024;
// `data:image/jpeg;base64,` is the longest accepted metadata prefix; base64
// adds four characters for every three input bytes (rounded up).
const BACKEND_RASTER_METADATA_MAX_CHARS =
  'data:image/jpeg;base64,'.length;
const BACKEND_RASTER_BASE64_MAX_CHARS =
  4 * Math.ceil(BACKEND_RASTER_MAX_BYTES / 3);
const BACKEND_RASTER_MAX_CHARS =
  BACKEND_RASTER_METADATA_MAX_CHARS + BACKEND_RASTER_BASE64_MAX_CHARS;
const BASE64_BODY = /^[A-Za-z0-9+/]+={0,2}$/;

/** Parse an absolute URL and return it only when it is HTTP(S). */
export function safeExternalUrl(value: string | null | undefined): string | null {
  if (typeof value !== 'string' || !value) return null;
  try {
    const url = new URL(value);
    return SAFE_LINK_PROTOCOLS.has(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

function safeRemoteImageUrl(value: string | null | undefined): string | null {
  const url = safeExternalUrl(value);
  if (!url) return null;
  try {
    return new URL(url).protocol === 'https:' ? url : null;
  } catch {
    return null;
  }
}

/**
 * Preserve the existing inline-image policy, including AVIF/APNG/BMP/ICO.
 * This is deliberately broader than the backend remote-page-asset policy.
 */
export function isAllowedInlineImageDataUrl(value: string): boolean {
  return typeof value === 'string' && SAFE_INLINE_IMAGE_DATA.test(value);
}

function base64CharValue(char: string): number {
  const code = char.charCodeAt(0);
  if (code >= 65 && code <= 90) return code - 65;
  if (code >= 97 && code <= 122) return code - 71;
  if (code >= 48 && code <= 57) return code + 4;
  return code === 43 ? 62 : 63;
}

/**
 * Accept only complete, canonical backend raster data URLs. Remote page
 * assets are limited to the four formats the Rust backend can prove from the
 * file signature, and the decoded size is capped at the backend's 10 MiB
 * limit.
 */
export function isAllowedBackendRasterDataUrl(value: string): boolean {
  if (
    typeof value !== 'string' ||
    value.length === 0 ||
    value.length > BACKEND_RASTER_MAX_CHARS
  ) {
    return false;
  }
  const comma = value.indexOf(',');
  if (comma < 0) return false;
  // The backend emits an exact lowercase media type; accepting only that
  // canonical form keeps malformed/parameterized variants out of the DOM.
  const metadata = value.slice(0, comma);
  if (!BACKEND_RASTER_DATA.test(metadata)) return false;
  const body = value.slice(comma + 1);
  if (body.length === 0 || body.length % 4 !== 0 || !BASE64_BODY.test(body)) {
    return false;
  }
  const padding = body.endsWith('==') ? 2 : body.endsWith('=') ? 1 : 0;
  // Standard encoders zero the unused low bits before padding. Rejecting
  // non-canonical padding keeps corrupted responses out of the DOM.
  if (padding === 2 && base64CharValue(body[body.length - 3]) % 16 !== 0) {
    return false;
  }
  if (padding === 1 && base64CharValue(body[body.length - 2]) % 4 !== 0) {
    return false;
  }
  const decodedBytes = (body.length / 4) * 3 - padding;
  return decodedBytes > 0 && decodedBytes <= BACKEND_RASTER_MAX_BYTES;
}

function isSafeImageSource(value: string): boolean {
  const trimmed = value.trim();
  if (/^data:/i.test(trimmed)) {
    return isAllowedInlineImageDataUrl(trimmed);
  }
  return safeExternalUrl(trimmed) !== null;
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

export interface RenderMarkdownOptions {
  /**
   * Backend-validated raster data URLs keyed by their inert remote URL.
   * Only values that pass `isAllowedBackendRasterDataUrl` are ever emitted as
   * `src`; callers cannot smuggle an active remote URL through this map.
   */
  resolvedImages?: ReadonlyMap<string, string>;
  /** Called with each normalized HTTPS remote image URL before hydration. */
  onRemoteImage?: (url: string) => void;
}

/**
 * Render one Markdown image as inert HTML. Remote URLs never become `src`
 * here unless a caller supplies a backend-validated raster data URL for that
 * exact URL; otherwise they are carried in a data attribute for hydration.
 */
function renderImageToken(
  href: string,
  title: string | null | undefined,
  alt: string | null | undefined,
  options?: RenderMarkdownOptions,
): string {
  const altAttr = escapeHtml(alt ?? '');
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';

  if (isAllowedInlineImageDataUrl(href)) {
    return `<img src="${escapeHtml(href)}" alt="${altAttr}"${titleAttr}>`;
  }

  const remote = safeRemoteImageUrl(href);
  if (remote) {
    options?.onRemoteImage?.(remote);
    const resolved = options?.resolvedImages?.get(remote);
    if (resolved && isAllowedBackendRasterDataUrl(resolved)) {
      return `<img src="${escapeHtml(resolved)}" alt="${altAttr}"${titleAttr}>`;
    }
    return `<img data-vl-remote-src="${escapeHtml(remote)}" alt="${altAttr}"${titleAttr}>`;
  }

  // Unsupported or relative image targets degrade to their alt text. No
  // active remote URL is emitted.
  return altAttr;
}

/**
 * Handle activation of a link inside sanitized Markdown.
 *
 * Every anchor is prevented from navigating the WebView. Only an HTTP(S)
 * target is handed to the caller (which opens it through the app's external
 * opener). Keyboard activation produces the same click path; auxclick covers
 * middle-click. This is defense in depth on top of the sanitizer removing
 * unsafe schemes entirely.
 */
export function activateMarkdownLink(
  event: { target: EventTarget | null; preventDefault(): void },
  openExternal: (url: string) => void,
): void {
  const target = event.target;
  if (!(target instanceof Element)) return;
  const anchor = target.closest('a');
  if (!anchor) return;
  event.preventDefault();
  const url = safeExternalUrl(anchor.getAttribute('href'));
  if (url) openExternal(url);
}

function resolveUrl(url: string, source?: MdSource): string {
  if (!url) return url;
  const trimmed = url.trim();
  if (trimmed.startsWith('//')) return `https:${trimmed}`;
  // Relative paths in CF/Modrinth HTML resolve against the platform origin.
  if (trimmed.startsWith('/')) {
    const base = source === 'curseforge' ? 'https://www.curseforge.com' : 'https://modrinth.com';
    return `${base}${trimmed}`;
  }
  return trimmed;
}

// DOMPurify's global URI regex cannot distinguish `href` from `src`: its
// built-in data-URI tag rule would keep `data:` on every image source. This
// hook applies the two policies separately after the allowlist pass. It is
// installed lazily because non-DOM test environments import this module
// without a window (DOMPurify has no hook API there).
let sanitizerHookInstalled = false;
function ensureSanitizerHook(): void {
  if (sanitizerHookInstalled) return;
  if (typeof DOMPurify.addHook !== 'function') return;
  DOMPurify.addHook('afterSanitizeAttributes', (node) => {
    if (node.nodeType !== 1) return;
    const element = node as Element;
    const tag = element.tagName.toLowerCase();

    const href = element.getAttribute('href');
    if (href !== null) {
      if (tag !== 'a' || !safeExternalUrl(href)) {
        element.removeAttribute('href');
      }
    }

    // The normal path comes from renderImageToken(), but this also makes
    // provider-supplied raw images safe: a remote src is moved to the inert
    // hydration attribute before the HTML is returned.
    const remote = element.getAttribute('data-vl-remote-src');
    if (remote !== null) {
      const safeRemote = tag === 'img' ? safeRemoteImageUrl(remote) : null;
      if (safeRemote) {
        element.setAttribute('data-vl-remote-src', safeRemote);
        element.removeAttribute('src');
      } else {
        element.removeAttribute('data-vl-remote-src');
      }
    }

    const src = element.getAttribute('src');
    if (src !== null) {
      if (tag !== 'img' || !isSafeImageSource(src)) {
        element.removeAttribute('src');
      } else if (!/^data:/i.test(src.trim())) {
        const safeRemote = safeRemoteImageUrl(src);
        if (safeRemote) {
          element.setAttribute('data-vl-remote-src', safeRemote);
          element.removeAttribute('src');
        } else {
          element.removeAttribute('src');
        }
      }
    }
  });
  sanitizerHookInstalled = true;
}

export function renderMarkdownToHtml(
  text: string,
  source?: MdSource,
  options?: RenderMarkdownOptions,
): string {
  if (!text) return '';
  ensureSanitizerHook();
  // Normalize raw <img>/<a> HTML (CurseForge bodies) to markdown so the
  // marked pipeline gets a single consistent input.
  const clean = text
    .replace(/<img\s[^>]*>/gi, (m) => {
      // Match full attribute names only: `data-vl-remote-src` must not be
      // mistaken for a provider-supplied `src`.
      const src = m.match(/(?:^|\s)src=["']([^"']+)["']/i);
      const altMatch = m.match(/(?:^|\s)alt=["']([^"']*)["']/i);
      const alt = altMatch ? altMatch[1] : '';
      return src ? `![${alt}](${resolveUrl(src[1], source)})` : '';
    })
    .replace(/<a[^>]+href=["']([^"']+)["'][^>]*>(.*?)<\/a>/gi, '[$2]($1)');
  try {
    const renderer = new marked.Renderer();
    renderer.image = ({ href, title, text }) =>
      renderImageToken(href, title, text, options);
    const html = marked.parse(clean, {
      gfm: true,
      breaks: false,
      renderer,
    }) as string;
    return DOMPurify.sanitize(html, {
      ALLOWED_TAGS: [
        'a', 'b', 'blockquote', 'br', 'code', 'del', 'div', 'em', 'h1',
        'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'i', 'img', 'ins', 'li',
        'ol', 'p', 'pre', 's', 'span', 'strong', 'sub', 'sup', 'table',
        'tbody', 'td', 'th', 'thead', 'tr', 'ul',
      ],
      ALLOWED_ATTR: ['href', 'src', 'alt', 'title', 'data-vl-remote-src'],
      // Links and non-data image sources must be HTTP(S). The afterSanitize
      // hook further restricts data: to the raster MIME allowlist on <img>.
      ALLOWED_URI_REGEXP: /^https?:/i,
      ALLOW_DATA_ATTR: false,
      FORBID_TAGS: ['script', 'iframe', 'object', 'embed', 'style', 'form', 'input', 'button'],
      FORBID_ATTR: [
        'onerror', 'onload', 'onclick', 'onmouseover', 'onfocus', 'onblur',
        'onchange', 'onsubmit', 'style', 'srcset', 'imagesrcset', 'sizes',
      ],
    });
  } catch {
    return '';
  }
}

/**
 * All HTTPS remote image URLs that `renderMarkdownToHtml` would emit inert
 * for this Markdown text, in first-seen order. Used by document previews that
 * cannot hydrate an iframe DOM directly and must resolve backend data URLs
 * before building the preview document.
 */
export function collectRemoteImageUrls(text: string, source?: MdSource): string[] {
  if (!text) return [];
  const urls = new Set<string>();
  renderMarkdownToHtml(text, source, {
    onRemoteImage: (url) => urls.add(url),
  });
  return Array.from(urls);
}

// ---- Remote image hydration -------------------------------------------------
// Markdown remote images are emitted inert. Hydration sends the inert URL to
// the backend and only installs a validated raster data URL. A failed request
// removes the inert URL and leaves alt text; it never restores a remote src.
//
// One queue is shared by in-DOM hydration and pre-render resolution
// (ModListPreview): duplicate URLs share a request, at most six requests are
// in flight, and both the pending URL set and cache are bounded. Subscriptions
// are lifecycle-aware: detaching an image, closing a view or switching
// projects prunes queued URLs and removes its subscriptions so a late
// response can only affect subscribers that are still active.

type ImageCacheEntry =
  | { status: 'loaded'; data: string }
  | { status: 'failed' };

interface PendingSubscription {
  readonly url: string;
  /** False once the owner was detached, cancelled or changed. */
  isActive(): boolean;
  /** `null` means the backend failed or returned a non-raster value. */
  deliver(data: string | null): void;
}

interface PendingEntry {
  state: 'queued' | 'inflight';
  readonly subs: Set<PendingSubscription>;
}

const MAX_CACHE_ENTRIES = 32;
const MAX_CACHE_DATA_CHARS = 24 * 1024 * 1024;
const MAX_PENDING_URLS = 64;
const MAX_CONCURRENT = 6;
// The backend HTTP client has a 120 s timeout. This outer bound prevents a
// resolver that never returns from leaving an image pending forever. It is a
// UI bound, not cancellation: a late backend response is ignored.
const HYDRATION_TIMEOUT_MS = 150_000;

const assetCache = new Map<string, ImageCacheEntry>();
let cachedDataChars = 0;
const pendingSubs = new Map<string, PendingEntry>();
const fetchQueue: string[] = [];
let activeFetches = 0;

function removeCacheEntry(url: string): void {
  const entry = assetCache.get(url);
  if (!entry) return;
  if (entry.status === 'loaded') cachedDataChars -= entry.data.length;
  assetCache.delete(url);
}

function cacheImage(url: string, entry: ImageCacheEntry): void {
  const previous = assetCache.get(url);
  if (previous) {
    if (previous.status === 'loaded') cachedDataChars -= previous.data.length;
    assetCache.delete(url);
  }
  assetCache.set(url, entry);
  if (entry.status === 'loaded') cachedDataChars += entry.data.length;
  // Bound both entry count and retained response size: browsing many pages
  // must not retain an unbounded collection of up-to-10 MiB data URLs.
  while (
    assetCache.size > MAX_CACHE_ENTRIES ||
    cachedDataChars > MAX_CACHE_DATA_CHARS
  ) {
    const oldest = assetCache.keys().next().value;
    if (oldest === undefined) break;
    removeCacheEntry(oldest);
  }
}

function readCacheEntry(url: string): ImageCacheEntry | undefined {
  const entry = assetCache.get(url);
  if (!entry) return undefined;
  // Refresh insertion order so a URL still used by an open page survives the
  // next eviction.
  assetCache.delete(url);
  assetCache.set(url, entry);
  return entry;
}

function removeQueuedUrl(url: string): void {
  const index = fetchQueue.indexOf(url);
  if (index >= 0) fetchQueue.splice(index, 1);
}

function pruneInactiveSubscriptions(): void {
  for (const [url, entry] of Array.from(pendingSubs.entries())) {
    for (const sub of Array.from(entry.subs)) {
      if (!sub.isActive()) entry.subs.delete(sub);
    }
    if (entry.state === 'queued' && entry.subs.size === 0) {
      pendingSubs.delete(url);
      removeQueuedUrl(url);
    }
  }
  // Compact any queue slots whose entry was removed by cancellation.
  if (fetchQueue.length > 0) {
    for (let i = fetchQueue.length - 1; i >= 0; i--) {
      const entry = pendingSubs.get(fetchQueue[i]);
      if (!entry || entry.state !== 'queued') fetchQueue.splice(i, 1);
    }
  }
}

function cancelSubscription(sub: PendingSubscription): void {
  const entry = pendingSubs.get(sub.url);
  if (!entry) return;
  entry.subs.delete(sub);
  if (entry.state === 'queued' && entry.subs.size === 0) {
    pendingSubs.delete(sub.url);
    removeQueuedUrl(sub.url);
  }
}

function failImage(img: HTMLImageElement, url: string): void {
  if (!img.isConnected || img.getAttribute('data-vl-remote-src') !== url) return;
  img.removeAttribute('data-vl-remote-src');
  img.removeAttribute('src');
  img.setAttribute('data-vl-state', 'failed');
}

function loadImage(img: HTMLImageElement, url: string, data: string): void {
  if (!img.isConnected || img.getAttribute('data-vl-remote-src') !== url) return;
  img.removeAttribute('data-vl-remote-src');
  img.removeAttribute('src');
  img.setAttribute('data-vl-state', 'loaded');
  img.src = data;
}

function invokePageAsset(url: string): Promise<string | null> {
  return new Promise((resolve, reject) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      reject(new Error('page asset hydration timed out'));
    }, HYDRATION_TIMEOUT_MS);

    try {
      invoke<string | null>('cmd_fetch_page_asset', { url }).then(
        (data) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          resolve(data);
        },
        (error) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          reject(error);
        },
      );
    } catch (error) {
      settled = true;
      clearTimeout(timer);
      reject(error);
    }
  });
}

function subscribeRemoteImage(
  url: string,
  handlers: Pick<PendingSubscription, 'isActive' | 'deliver'>,
): PendingSubscription | null {
  let entry = pendingSubs.get(url);
  if (!entry) {
    if (pendingSubs.size >= MAX_PENDING_URLS) return null;
    entry = { state: 'queued', subs: new Set() };
    pendingSubs.set(url, entry);
    fetchQueue.push(url);
  }
  const sub: PendingSubscription = { url, ...handlers };
  entry.subs.add(sub);
  startNext();
  return sub;
}

function startNext(): void {
  while (activeFetches < MAX_CONCURRENT && fetchQueue.length > 0) {
    const url = fetchQueue.shift()!;
    const entry = pendingSubs.get(url);
    if (!entry || entry.state !== 'queued') continue;
    for (const sub of Array.from(entry.subs)) {
      if (!sub.isActive()) entry.subs.delete(sub);
    }
    if (entry.subs.size === 0) {
      pendingSubs.delete(url);
      continue;
    }
    entry.state = 'inflight';
    activeFetches++;
    invokePageAsset(url)
      .then((data) => {
        const validData =
          data !== null && isAllowedBackendRasterDataUrl(data) ? data : null;
        if (validData) {
          cacheImage(url, { status: 'loaded', data: validData });
        } else {
          cacheImage(url, { status: 'failed' });
        }
        for (const sub of Array.from(entry.subs)) {
          if (!sub.isActive()) {
            entry.subs.delete(sub);
            continue;
          }
          sub.deliver(validData);
        }
      })
      .catch(() => {
        cacheImage(url, { status: 'failed' });
        for (const sub of Array.from(entry.subs)) {
          if (!sub.isActive()) {
            entry.subs.delete(sub);
            continue;
          }
          sub.deliver(null);
        }
      })
      .finally(() => {
        if (pendingSubs.get(url) === entry) pendingSubs.delete(url);
        activeFetches--;
        startNext();
      });
  }
}

/**
 * Resolve every inert Markdown image inside `root` through the backend.
 * Call after rendering markdown into the DOM (e.g. in an effect keyed on
 * the detail object). Returns a cleanup function: call it when the view
 * closes or switches away to cancel queued work and detach subscriptions.
 */
export function hydrateRemoteImages(root: HTMLElement | null | undefined): () => void {
  if (!root) return () => {};
  pruneInactiveSubscriptions();
  const owned: Array<{ sub: PendingSubscription; img: HTMLImageElement; url: string }> = [];
  const imgs = root.querySelectorAll<HTMLImageElement>('img[data-vl-remote-src]');
  imgs.forEach((img) => {
    if (!img.isConnected || img.getAttribute('data-vl-state') !== null) return;
    img.removeAttribute('src');
    const raw = img.getAttribute('data-vl-remote-src');
    const url = safeRemoteImageUrl(raw);
    if (!url) {
      if (raw) failImage(img, raw);
      else img.removeAttribute('data-vl-remote-src');
      return;
    }
    img.setAttribute('data-vl-remote-src', url);

    const cached = readCacheEntry(url);
    if (cached?.status === 'loaded') {
      if (isAllowedBackendRasterDataUrl(cached.data)) {
        loadImage(img, url, cached.data);
      } else {
        cacheImage(url, { status: 'failed' });
        failImage(img, url);
      }
      return;
    }
    if (cached?.status === 'failed') {
      failImage(img, url);
      return;
    }

    img.setAttribute('data-vl-state', 'pending');
    const sub = subscribeRemoteImage(url, {
      isActive: () =>
        img.isConnected &&
        img.getAttribute('data-vl-remote-src') === url &&
        img.getAttribute('data-vl-state') === 'pending',
      deliver: (data) => {
        if (!img.isConnected || img.getAttribute('data-vl-remote-src') !== url) return;
        if (data) loadImage(img, url, data);
        else failImage(img, url);
      },
    });
    if (!sub) {
      // The pending queue is bounded; refuse this image instead of growing the
      // queue unboundedly for a huge or malicious description.
      failImage(img, url);
      return;
    }
    owned.push({ sub, img, url });
  });
  return () => {
    for (const { sub, img, url } of owned) {
      cancelSubscription(sub);
      // If the same DOM survived a cancelled effect (not a full unmount),
      // allow a later hydration pass to retry pending images.
      if (
        img.isConnected &&
        img.getAttribute('data-vl-remote-src') === url &&
        img.getAttribute('data-vl-state') === 'pending'
      ) {
        img.removeAttribute('data-vl-state');
      }
    }
    owned.length = 0;
    pruneInactiveSubscriptions();
  };
}

/**
 * Resolve remote Markdown image URLs through the shared hydration queue for
 * callers that cannot mutate their rendered DOM (the sandboxed preview
 * iframe). The callback receives only backend-validated raster data URLs for
 * the exact requested URL. Returns a cancel function; after cancellation no
 * late response invokes the callback or remains queued.
 */
export function resolveRemoteImages(
  urls: readonly string[],
  onLoaded: (url: string, data: string) => void,
): () => void {
  const unique: string[] = [];
  const seen = new Set<string>();
  for (const raw of urls) {
    const url = safeRemoteImageUrl(raw);
    if (!url || seen.has(url)) continue;
    seen.add(url);
    unique.push(url);
  }
  let cancelled = false;
  const subscriptions: PendingSubscription[] = [];
  for (const url of unique) {
    if (cancelled) break;
    const cached = readCacheEntry(url);
    if (cached?.status === 'loaded') {
      if (isAllowedBackendRasterDataUrl(cached.data)) {
        onLoaded(url, cached.data);
      } else {
        cacheImage(url, { status: 'failed' });
      }
      continue;
    }
    if (cached?.status === 'failed') continue;
    const sub = subscribeRemoteImage(url, {
      isActive: () => !cancelled,
      deliver: (data) => {
        if (!cancelled && data) onLoaded(url, data);
      },
    });
    if (sub) subscriptions.push(sub);
  }
  pruneInactiveSubscriptions();
  return () => {
    cancelled = true;
    for (const sub of subscriptions) cancelSubscription(sub);
    subscriptions.length = 0;
    pruneInactiveSubscriptions();
  };
}
