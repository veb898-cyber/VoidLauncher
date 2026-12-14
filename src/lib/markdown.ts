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

/** Parse an absolute URL and return it only when it is HTTP(S). */
export function safeExternalUrl(value: string | null | undefined): string | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    return SAFE_LINK_PROTOCOLS.has(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

function isSafeImageSource(value: string): boolean {
  const trimmed = value.trim();
  if (/^data:/i.test(trimmed)) {
    return SAFE_INLINE_IMAGE_DATA.test(trimmed);
  }
  return safeExternalUrl(trimmed) !== null;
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

    const src = element.getAttribute('src');
    if (src !== null) {
      if (tag !== 'img' || !isSafeImageSource(src)) {
        element.removeAttribute('src');
      }
    }
  });
  sanitizerHookInstalled = true;
}

export function renderMarkdownToHtml(text: string, source?: MdSource): string {
  if (!text) return '';
  ensureSanitizerHook();
  // Normalize raw <img>/<a> HTML (CurseForge bodies) to markdown so the
  // marked pipeline gets a single consistent input.
  const clean = text
    .replace(/<img\s[^>]*>/gi, (m) => {
      const src = m.match(/src=["']([^"']+)["']/i);
      const altMatch = m.match(/alt=["']([^"']*)["']/i);
      const alt = altMatch ? altMatch[1] : '';
      return src ? `![${alt}](${resolveUrl(src[1], source)})` : '';
    })
    .replace(/<a[^>]+href=["']([^"']+)["'][^>]*>(.*?)<\/a>/gi, '[$2]($1)');
  try {
    const html = marked.parse(clean, { gfm: true, breaks: false }) as string;
    return DOMPurify.sanitize(html, {
      ALLOWED_TAGS: [
        'a', 'b', 'blockquote', 'br', 'code', 'del', 'div', 'em', 'h1',
        'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'i', 'img', 'ins', 'li',
        'ol', 'p', 'pre', 's', 'span', 'strong', 'sub', 'sup', 'table',
        'tbody', 'td', 'th', 'thead', 'tr', 'ul',
      ],
      ALLOWED_ATTR: ['href', 'src', 'alt', 'title'],
      // Links and non-data image sources must be HTTP(S). The afterSanitize
      // hook further restricts data: to the raster MIME allowlist on <img>.
      ALLOWED_URI_REGEXP: /^https?:/i,
      FORBID_TAGS: ['script', 'iframe', 'object', 'embed', 'style', 'form', 'input', 'button'],
      FORBID_ATTR: ['onerror', 'onload', 'onclick', 'onmouseover', 'onfocus', 'onblur', 'onchange', 'onsubmit', 'style'],
    });
  } catch {
    return '';
  }
}

// ---- Remote image hydration -------------------------------------------------
// The webview loads <img src="https://..."> through the system proxy only —
// no proxy->direct fallback — so images on small hosts often fail to appear.
// After mounting, every remote image is re-fetched through the backend
// (cmd_fetch_page_asset: retries, direct fallback, SSRF guard) and swapped
// to a data URL. If the backend fetch fails too, the original src is kept as
// a last-resort fallback (same behavior as Prism Launcher).

const assetCache = new Map<string, string>(); // url -> data URL ('' = failed)
const pendingSubs = new Map<string, HTMLImageElement[]>();
let activeFetches = 0;
const fetchQueue: string[] = [];
const MAX_CONCURRENT = 6;

function startNext() {
  while (activeFetches < MAX_CONCURRENT && fetchQueue.length > 0) {
    const url = fetchQueue.shift()!;
    activeFetches++;
    invoke<string | null>('cmd_fetch_page_asset', { url })
      .then((data) => {
        if (data) {
          assetCache.set(url, data);
          for (const img of pendingSubs.get(url) ?? []) img.src = data;
        } else {
          assetCache.set(url, '');
        }
      })
      .catch(() => { assetCache.set(url, ''); })
      .finally(() => {
        pendingSubs.delete(url);
        activeFetches--;
        startNext();
      });
  }
}

/**
 * Swap every remote image inside `root` for a backend-fetched data URL.
 * Call after rendering markdown into the DOM (e.g. in an effect keyed on
 * the detail object).
 */
export function hydrateRemoteImages(root: HTMLElement | null | undefined): void {
  if (!root) return;
  const imgs = root.querySelectorAll('img');
  imgs.forEach((img) => {
    const src = img.getAttribute('src') ?? '';
    if (!/^https?:\/\//i.test(src)) return;
    const cached = assetCache.get(src);
    if (cached) { img.src = cached; return; }
    if (cached === '') return; // failed earlier this session; keep original src
    const subs = pendingSubs.get(src) ?? [];
    if (subs.length === 0) fetchQueue.push(src);
    subs.push(img);
    pendingSubs.set(src, subs);
    startNext();
  });
}
