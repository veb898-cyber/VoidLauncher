// @vitest-environment jsdom
// This suite mocks the Tauri IPC (`cmd_fetch_page_asset`) to test the
// frontend Markdown/HTML sanitizer and hydration contract. It does not
// exercise the real Rust network/SSRF/MIME-sniffing backend; those command
// checks are covered by Rust tests in `src-tauri/src/commands/misc.rs`.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  activateMarkdownLink,
  collectRemoteImageUrls,
  hydrateRemoteImages,
  isAllowedBackendRasterDataUrl,
  isAllowedInlineImageDataUrl,
  renderMarkdownToHtml,
  resolveRemoteImages,
  safeExternalUrl,
} from './markdown';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
import { invoke } from '@tauri-apps/api/core';

function parse(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

const PNG = 'data:image/png;base64,AAAA';
const SVG = 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=';

describe('safe Markdown link policy', () => {
  it('removes navigation to data, script, file, blob and mailto schemes', () => {
    const urls = [
      SVG,
      PNG,
      'DATA:IMAGE/SVG+XML;BASE64,PHN2Zz48L3N2Zz4=',
      '%64ata:image/svg+xml;base64,PHN2Zz48L3N2Zz4=',
      'javascript:alert(1)',
      'JaVaScRiPt:alert(1)',
      'java%73cript:alert(1)',
      'file:///C:/Windows/win.ini',
      'vbscript:msgbox(1)',
      'blob:https://example.com/abc',
      'mailto:test@example.com',
    ];
    for (const url of urls) {
      const doc = parse(renderMarkdownToHtml(`[open](${url})`));
      expect(doc.querySelector('a')?.getAttribute('href') ?? null, url).toBeNull();
    }
  });

  it('keeps HTTP(S) links and strips target/rel navigation hints', () => {
    const https = parse(renderMarkdownToHtml('[secure](HTTPS://EXAMPLE.COM/path)'));
    expect(https.querySelector('a')?.getAttribute('href')).toContain('HTTPS://EXAMPLE.COM/path');

    const target = parse(
      renderMarkdownToHtml(
        '<a href="https://example.com" target="_blank" rel="opener noopener">open</a>',
      ),
    );
    const anchor = target.querySelector('a');
    expect(anchor?.getAttribute('href')).toBe('https://example.com');
    expect(anchor?.getAttribute('target')).toBeNull();
    expect(anchor?.getAttribute('rel')).toBeNull();
  });

  it('allows raster inline images including AVIF, APNG, BMP and ICO but not SVG/XML', () => {
    for (const inline of [
      PNG,
      'data:image/jpeg;base64,AAAA',
      'data:image/gif;base64,AAAA',
      'data:image/webp;base64,AAAA',
      'data:image/avif;base64,AAAA',
      'data:image/apng;base64,AAAA',
      'data:image/bmp;base64,AAAA',
      'data:image/x-icon;base64,AAAA',
    ]) {
      expect(isAllowedInlineImageDataUrl(inline), inline).toBe(true);
      const doc = parse(renderMarkdownToHtml(`![alt](${inline})`));
      expect(doc.querySelector('img')?.getAttribute('src'), inline).toBe(inline);
    }

    for (const inline of [
      SVG,
      'data:image/svg+xml,<svg></svg>',
      'data:application/xml;base64,AAAA',
      'data:text/html;base64,AAAA',
    ]) {
      expect(isAllowedInlineImageDataUrl(inline), inline).toBe(false);
      const doc = parse(renderMarkdownToHtml(`![alt](${inline})`));
      expect(doc.querySelector('img')?.getAttribute('src') ?? null, inline).toBeNull();
    }

    const remote = parse(renderMarkdownToHtml('![alt](https://example.com/a.png)'));
    const remoteImg = remote.querySelector('img');
    expect(remoteImg?.getAttribute('src')).toBeNull();
    expect(remoteImg?.getAttribute('data-vl-remote-src')).toBe(
      'https://example.com/a.png',
    );
  });

  it('drops srcset, active content, event handlers and inline style', () => {
    const doc = parse(
      renderMarkdownToHtml(
        `<img src="${PNG}" srcset="data:image/svg+xml;base64,AAAA" onerror="alert(1)">
         <iframe src="https://example.com"></iframe>
         <object data="data:text/html;base64,AAAA"></object>
         <embed src="data:image/svg+xml;base64,AAAA">
         <svg><a href="javascript:alert(1)">svg link</a></svg>
         <p style="position:fixed;inset:0">styled</p>`,
      ),
    );
    expect(doc.querySelector('img')?.getAttribute('srcset')).toBeNull();
    expect(doc.querySelector('img')?.getAttribute('onerror')).toBeNull();
    expect(doc.querySelector('iframe')).toBeNull();
    expect(doc.querySelector('object')).toBeNull();
    expect(doc.querySelector('embed')).toBeNull();
    expect(doc.querySelector('svg')).toBeNull();
    expect(doc.querySelector('p')?.getAttribute('style')).toBeNull();
  });

  it('parses only HTTP(S) as safe external targets', () => {
    expect(safeExternalUrl('https://example.com')).toBe('https://example.com/');
    expect(safeExternalUrl('HTTP://EXAMPLE.COM/x')).toBe('http://example.com/x');
    expect(safeExternalUrl(' \nhttps://example.com ')).toBe('https://example.com/');
    for (const value of [
      SVG,
      'DATA:IMAGE/SVG+XML;BASE64,PHN2Zz48L3N2Zz4=',
      '%64ata:image/svg+xml;base64,PHN2Zz48L3N2Zz4=',
      'data:image/png;base64,AAAA',
      'javascript:alert(1)',
      '%6aavascript:alert(1)',
      'file:///C:/Windows/win.ini',
      'vbscript:msgbox(1)',
      'blob:https://example.com/abc',
      'mailto:test@example.com',
      '',
    ]) {
      expect(safeExternalUrl(value), value).toBeNull();
    }
  });
});

describe('Markdown link activation', () => {
  it('prevents WebView navigation for every anchor and opens only HTTP(S)', () => {
    const container = document.createElement('div');
    const unsafe = document.createElement('a');
    unsafe.href = SVG;
    unsafe.textContent = 'unsafe';
    const safe = document.createElement('a');
    safe.href = 'https://example.com/';
    const span = document.createElement('span');
    span.textContent = 'safe';
    safe.appendChild(span);
    container.append(unsafe, safe);
    document.body.appendChild(container);

    const opened: string[] = [];
    const listener = (event: Event) =>
      activateMarkdownLink(event, (url) => opened.push(url));
    container.addEventListener('click', listener);

    const unsafeEvent = new MouseEvent('click', { bubbles: true, cancelable: true });
    unsafe.dispatchEvent(unsafeEvent);
    expect(unsafeEvent.defaultPrevented).toBe(true);
    expect(opened).toEqual([]);

    const safeEvent = new MouseEvent('click', { bubbles: true, cancelable: true });
    span.dispatchEvent(safeEvent);
    expect(safeEvent.defaultPrevented).toBe(true);
    expect(opened).toEqual(['https://example.com/']);

    const outside = document.createElement('div');
    outside.textContent = 'not a link';
    container.appendChild(outside);
    const outsideEvent = new MouseEvent('click', { bubbles: true, cancelable: true });
    outside.dispatchEvent(outsideEvent);
    expect(outsideEvent.defaultPrevented).toBe(false);

    container.removeEventListener('click', listener);
    container.remove();
  });

  it('applies the same policy to auxclick', () => {
    const anchor = document.createElement('a');
    anchor.href = SVG;
    document.body.appendChild(anchor);
    const opened: string[] = [];
    const listener = (event: Event) =>
      activateMarkdownLink(event, (url) => opened.push(url));
    anchor.addEventListener('auxclick', listener);
    const event = new MouseEvent('auxclick', { bubbles: true, cancelable: true });
    anchor.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(opened).toEqual([]);
    anchor.removeEventListener('auxclick', listener);
    anchor.remove();
  });
});

const REMOTE = 'https://images.example/a.png';
const remoteFor = (name: string): string => `https://images.example/${name}.png`;
const PNG_DATA = 'data:image/png;base64,AAAA';
const JPEG_DATA = 'data:image/jpeg;base64,AAAA';
const GIF_DATA = 'data:image/gif;base64,AAAA';
const WEBP_DATA = 'data:image/webp;base64,AAAA';
const AVIF_DATA = 'data:image/avif;base64,AAAA';
const SVG_DATA = 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=';

function flushAsync(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

describe('inert Markdown image hydration (mock IPC contract)', () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    document.body.innerHTML = '';
  });

  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = '';
  });

  it('stores remote images inert before DOM insertion', () => {
    const html = renderMarkdownToHtml(`![alt](${REMOTE})`);
    expect(html).not.toMatch(/\ssrc="https:\/\/images\.example\/a\.png"/);
    expect(html).toContain('data-vl-remote-src="https://images.example/a.png"');
    expect(html).toContain('alt="alt"');
  });

  it('normalizes raw CurseForge images to the same inert form', () => {
    const doc = parse(
      renderMarkdownToHtml(`<img src="${REMOTE}" alt="raw">`),
    );
    const img = doc.querySelector('img');
    expect(img?.getAttribute('src')).toBeNull();
    expect(img?.getAttribute('data-vl-remote-src')).toBe(REMOTE);
    expect(img?.getAttribute('alt')).toBe('raw');
  });

  it('does not trust provider-supplied hydration attributes', () => {
    const doc = parse(
      renderMarkdownToHtml(
        '<img data-vl-remote-src="https://evil.example/x.png" alt="forged">',
      ),
    );
    expect(doc.querySelector('img')).toBeNull();
  });

  it('keeps the broader inline image allowlist, including AVIF', () => {
    for (const data of [PNG_DATA, AVIF_DATA, 'data:image/bmp;base64,AAAA']) {
      const doc = parse(renderMarkdownToHtml(`![inline](${data})`));
      expect(doc.querySelector('img')?.getAttribute('src')).toBe(data);
    }
    const svg = parse(renderMarkdownToHtml(`![svg](${SVG_DATA})`));
    expect(svg.querySelector('img')).toBeNull();
  });

  it('does not carry srcset or picture sources into the inert HTML', () => {
    const doc = parse(
      renderMarkdownToHtml(
        '<picture><source srcset="https://evil.example/x.png"><img src="https://images.example/a.png" srcset="https://evil.example/y.png" alt="x"></picture>',
      ),
    );
    const img = doc.querySelector('img');
    expect(img?.getAttribute('src')).toBeNull();
    expect(img?.getAttribute('srcset')).toBeNull();
    expect(doc.querySelector('source')).toBeNull();
    expect(img?.getAttribute('data-vl-remote-src')).toBe(REMOTE);
  });

  it('accepts only the four validated backend raster formats', () => {
    for (const data of [
      PNG_DATA,
      JPEG_DATA,
      GIF_DATA,
      WEBP_DATA,
      'data:image/png;base64,AA==',
      'data:image/png;base64,AAA=',
    ]) {
      expect(isAllowedBackendRasterDataUrl(data), data).toBe(true);
    }
    for (const data of [
      SVG_DATA,
      AVIF_DATA,
      'data:image/apng;base64,AAAA',
      'data:image/bmp;base64,AAAA',
      'data:image/x-icon;base64,AAAA',
      'data:image/jpg;base64,AAAA',
      'data:image/pjpeg;base64,AAAA',
      'data:image/tiff;base64,AAAA',
      'data:image/x-png;base64,AAAA',
      'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=',
      'DATA:IMAGE/PNG;BASE64,AAAA',
      'Data:Image/Png;BasE64,AAAA',
      'data:image/png;charset=utf-8;base64,AAAA',
      'data:image/png;base64;foo,AAAA',
      'data:image/png;base64,AAA',
      'data:image/png;base64,====',
      'data:image/png;base64,',
      'data:image/png;base64,AB==',
      'data:image/png;base64,AAB=',
      'data:image/png;base64,AA*A',
      'data:image/png;base64,AA A',
      'data:image/png;base64,AA=A',
      'data:image/png;base64,+=AA',
      'data:image/png;base64,AAAA\n',
      'data:image/png;base64,AAAA ',
      'data:text/html;base64,AAAA',
      'data:image/png;base64',
      'data:image/png;base64,AAAA#',
    ]) {
      expect(isAllowedBackendRasterDataUrl(data), data).toBe(false);
    }
    expect(isAllowedBackendRasterDataUrl(null as unknown as string)).toBe(false);
    expect(isAllowedBackendRasterDataUrl(undefined as unknown as string)).toBe(false);
  });

  it('caps the decoded backend response at 10 MiB', () => {
    const prefix = 'data:image/png;base64,';
    // 3 full base64 quanta (3 bytes each) plus one padded byte = 10 MiB.
    const fullGroups = Math.floor((10 * 1024 * 1024) / 3);
    const fullGroupsChars = 'A'.repeat(fullGroups * 4);
    const atCap = `${prefix}${fullGroupsChars}AA==`;
    const overCap = `${prefix}${fullGroupsChars}AAA=`;
    expect(isAllowedBackendRasterDataUrl(atCap)).toBe(true);
    expect(isAllowedBackendRasterDataUrl(overCap)).toBe(false);
    expect(
      isAllowedBackendRasterDataUrl(`${prefix}${'A'.repeat(fullGroups * 4 + 4)}`),
    ).toBe(false);
  });

  it('keeps AVIF in the inline policy but not in the backend policy', () => {
    expect(isAllowedInlineImageDataUrl(AVIF_DATA)).toBe(true);
    expect(isAllowedBackendRasterDataUrl(AVIF_DATA)).toBe(false);
  });

  it('loads a validated backend raster response', async () => {
    const remote = remoteFor('loads');
    vi.mocked(invoke).mockResolvedValue(PNG_DATA);
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
    const img = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    await flushAsync();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(img.getAttribute('src')).toBe(PNG_DATA);
    expect(img.getAttribute('data-vl-remote-src')).toBeNull();
    expect(img.getAttribute('data-vl-state')).toBe('loaded');
  });

  it('rejects SVG, XML, AVIF and malformed backend responses without restoring the URL', async () => {
    for (const [index, response] of [
      SVG_DATA,
      AVIF_DATA,
      'data:image/png;base64,AAA',
      'data:image/png;base64,AB==',
      '<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"></svg>',
      '',
    ].entries()) {
      const remote = remoteFor(`reject-${index}`);
      vi.mocked(invoke).mockReset();
      vi.mocked(invoke).mockResolvedValue(response);
      document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
      const img = document.querySelector('img')!;
      hydrateRemoteImages(document.body);
      await flushAsync();
      expect(img.getAttribute('src')).toBeNull();
      expect(img.getAttribute('data-vl-remote-src')).toBeNull();
      expect(img.getAttribute('data-vl-state')).toBe('failed');
    }
  });

  it('leaves a safe placeholder for null and rejected responses', async () => {
    const nullRemote = remoteFor('null');
    vi.mocked(invoke).mockResolvedValue(null);
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${nullRemote})`);
    const nullImg = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(nullImg.getAttribute('src')).toBeNull();
    expect(nullImg.getAttribute('data-vl-remote-src')).toBeNull();
    expect(nullImg.getAttribute('data-vl-state')).toBe('failed');

    const rejectedRemote = remoteFor('rejected');
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockRejectedValue(new Error('offline'));
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${rejectedRemote})`);
    const rejectedImg = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(rejectedImg.getAttribute('src')).toBeNull();
    expect(rejectedImg.getAttribute('data-vl-remote-src')).toBeNull();
    expect(rejectedImg.getAttribute('data-vl-state')).toBe('failed');
  });

  it('shares one request for duplicate URLs', async () => {
    const remote = remoteFor('duplicate');
    vi.mocked(invoke).mockResolvedValue(PNG_DATA);
    document.body.innerHTML = renderMarkdownToHtml(
      `![one](${remote}) and ![two](${remote})`,
    );
    const imgs = Array.from(document.querySelectorAll('img'));
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(imgs.map((img) => img.getAttribute('src'))).toEqual([
      PNG_DATA,
      PNG_DATA,
    ]);
  });

  it('does not duplicate requests on repeated hydration', async () => {
    const remote = remoteFor('repeat');
    vi.mocked(invoke).mockResolvedValue(PNG_DATA);
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
    hydrateRemoteImages(document.body);
    await flushAsync();
    vi.mocked(invoke).mockClear();
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(invoke).not.toHaveBeenCalled();
  });

  it('does not duplicate requests while hydration is pending', async () => {
    const remote = remoteFor('pending-dedupe');
    let resolveRequest!: (value: string | null) => void;
    vi.mocked(invoke).mockReturnValue(
      new Promise((resolve) => {
        resolveRequest = resolve;
      }),
    );
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
    hydrateRemoteImages(document.body);
    hydrateRemoteImages(document.body);
    expect(invoke).toHaveBeenCalledTimes(1);
    resolveRequest(PNG_DATA);
    await flushAsync();
    expect(document.querySelector('img')?.getAttribute('src')).toBe(PNG_DATA);
  });

  it('limits concurrent backend requests to six', async () => {
    const urls = Array.from({ length: 8 }, (_, i) => remoteFor(`concurrency-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    document.body.innerHTML = renderMarkdownToHtml(
      urls.map((url, i) => `![c${i}](${url})`).join(' '),
    );
    const imgs = Array.from(document.querySelectorAll('img'));
    const calledUrls = () =>
      vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url);

    hydrateRemoteImages(document.body);
    expect(calledUrls()).toEqual(urls.slice(0, 6));
    expect(resolvers.has(urls[6])).toBe(false);

    resolvers.get(urls[0])!(PNG_DATA);
    await flushAsync();
    expect(calledUrls()).toEqual(urls.slice(0, 7));
    expect(resolvers.has(urls[6])).toBe(true);

    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    expect(calledUrls()).toEqual(urls);
    expect(resolvers.has(urls[7])).toBe(true);
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    expect(imgs.every((img) => img.getAttribute('src') === PNG_DATA)).toBe(true);
    expect(imgs.every((img) => img.getAttribute('data-vl-state') === 'loaded')).toBe(true);
  });

  it('bounds the module cache and evicts the oldest entries', async () => {
    const urls = Array.from({ length: 40 }, (_, i) => remoteFor(`cache-bound-${i}`));
    vi.mocked(invoke).mockResolvedValue(PNG_DATA);
    document.body.innerHTML = renderMarkdownToHtml(
      urls.map((url, i) => `![b${i}](${url})`).join(' '),
    );
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(invoke).toHaveBeenCalledTimes(urls.length);
    const imgs = Array.from(document.querySelectorAll('img'));
    expect(imgs.every((img) => img.getAttribute('src') === PNG_DATA)).toBe(true);

    vi.mocked(invoke).mockClear();
    document.body.innerHTML = renderMarkdownToHtml(
      `![first](${urls[0]}) ![last](${urls[urls.length - 1]})`,
    );
    hydrateRemoteImages(document.body);
    await flushAsync();
    expect(invoke).toHaveBeenCalledTimes(1);
    const [first, last] = Array.from(document.querySelectorAll('img'));
    expect(first.getAttribute('src')).toBe(PNG_DATA);
    expect(last.getAttribute('src')).toBe(PNG_DATA);
  });

  it('ignores a stale response after the inert URL on the image changes', async () => {
    const oldRemote = remoteFor('stale-attr-old');
    const newRemote = remoteFor('stale-attr-new');
    let resolveRequest!: (value: string | null) => void;
    vi.mocked(invoke).mockReturnValue(
      new Promise((resolve) => {
        resolveRequest = resolve;
      }),
    );
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${oldRemote})`);
    const img = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    img.setAttribute('data-vl-remote-src', newRemote);
    resolveRequest(PNG_DATA);
    await flushAsync();
    expect(img.getAttribute('src')).toBeNull();
    expect(img.getAttribute('data-vl-state')).toBe('pending');
  });

  it('does not mutate a detached image from a stale promise', async () => {
    const remote = remoteFor('stale');
    let resolveRequest!: (value: string | null) => void;
    vi.mocked(invoke).mockReturnValue(
      new Promise((resolve) => {
        resolveRequest = resolve;
      }),
    );
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
    const oldImg = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    document.body.innerHTML = '';
    resolveRequest(PNG_DATA);
    await flushAsync();
    expect(oldImg.getAttribute('src')).toBeNull();
    expect(oldImg.getAttribute('data-vl-state')).toBe('pending');
  });

  it('fails pending images after the hydration timeout', async () => {
    const remote = remoteFor('timeout');
    vi.useFakeTimers();
    vi.mocked(invoke).mockReturnValue(new Promise(() => {}));
    document.body.innerHTML = renderMarkdownToHtml(`![alt](${remote})`);
    const img = document.querySelector('img')!;
    hydrateRemoteImages(document.body);
    vi.advanceTimersByTime(150_000);
    await Promise.resolve();
    await Promise.resolve();
    expect(img.getAttribute('src')).toBeNull();
    expect(img.getAttribute('data-vl-remote-src')).toBeNull();
    expect(img.getAttribute('data-vl-state')).toBe('failed');
  });

  it('normalizes raw HTML images case-insensitively and drops unsafe variants', () => {
    const doc = parse(
      renderMarkdownToHtml(
        `<IMG
          SRC="https://images.example/raw-upper.png" ALT="upper" ONERROR="alert(1)">
         <img data-src="https://images.example/lazy.png" alt="lazy">
         <img src="data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=" alt="rawsvg">
         <img src=${REMOTE} alt="unquoted">
         <img alt="only-alt" data-vl-remote-src="${REMOTE}">`,
      ),
    );
    const imgs = Array.from(doc.querySelectorAll('img'));
    expect(imgs).toHaveLength(1);
    expect(imgs[0].getAttribute('src')).toBeNull();
    expect(imgs[0].getAttribute('data-vl-remote-src')).toBe(remoteFor('raw-upper'));
    expect(imgs[0].getAttribute('alt')).toBe('upper');
    expect(imgs[0].getAttribute('onerror')).toBeNull();
  });

  it('sanitizer hook strips non-anchor href and removes malformed raw image tags', () => {
    const doc = parse(
      renderMarkdownToHtml(
        `<div href="https://example.com/raw">raw</div>
         <img src = "https://images.example/hook.png" alt="hook" onerror="alert(1)">
         <a/href="javascript:alert(1)">bad</a>`,
      ),
    );
    expect(doc.querySelector('div')?.getAttribute('href') ?? null).toBeNull();
    expect(doc.querySelector('img')).toBeNull();
    expect(doc.querySelector('a')?.getAttribute('href') ?? null).toBeNull();
  });

  it('only embeds backend-validated raster data URLs for resolved images', () => {
    const remote = remoteFor('resolved-map');
    const resolvedImages = new Map<string, string>();
    resolvedImages.set(remote, 'https://evil.example/active.png');
    const activeBypass = parse(
      renderMarkdownToHtml(`![alt](${remote})`, undefined, { resolvedImages }),
    );
    expect(activeBypass.querySelector('img')?.getAttribute('src')).toBeNull();
    expect(activeBypass.querySelector('img')?.getAttribute('data-vl-remote-src')).toBe(remote);

    resolvedImages.set(remote, SVG_DATA);
    const svg = parse(
      renderMarkdownToHtml(`![alt](${remote})`, undefined, { resolvedImages }),
    );
    expect(svg.querySelector('img')?.getAttribute('src')).toBeNull();

    resolvedImages.set(remote, PNG_DATA);
    const valid = parse(
      renderMarkdownToHtml(`![alt](${remote})`, undefined, { resolvedImages }),
    );
    const img = valid.querySelector('img');
    expect(img?.getAttribute('src')).toBe(PNG_DATA);
    expect(img?.getAttribute('data-vl-remote-src')).toBeNull();
  });

  it('collects unique normalized HTTPS remote image URLs in order', () => {
    const first = remoteFor('collect-first');
    const second = remoteFor('collect-second');
    const text = [
      `![a](${first})`,
      `![b](${first})`,
      `<img src="${second}" alt="c">`,
      '<img src="/relative.png" alt="d">',
      '![inline](data:image/png;base64,AAAA)',
      '![plain](http://insecure.example/a.png)',
    ].join(' ');
    expect(collectRemoteImageUrls(text)).toEqual([
      first,
      second,
      'https://modrinth.com/relative.png',
    ]);
  });

  it('cancels queued work when the view cleanup runs and allows re-hydration', async () => {
    const urls = Array.from({ length: 8 }, (_, i) => remoteFor(`cleanup-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    document.body.innerHTML = renderMarkdownToHtml(
      urls.map((url, i) => `![x${i}](${url})`).join(' '),
    );
    const imgs = Array.from(document.querySelectorAll('img'));
    const cancel = hydrateRemoteImages(document.body);
    const calledUrls = () =>
      vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url);
    expect(calledUrls()).toEqual(urls.slice(0, 6));

    cancel();
    // Still connected pending images are reset so a later hydration can retry.
    expect(imgs[0].getAttribute('data-vl-state')).toBeNull();
    expect(imgs[0].getAttribute('data-vl-remote-src')).toBe(urls[0]);

    resolvers.get(urls[0])!(PNG_DATA);
    await flushAsync();
    // Cancelled queued URLs must not start.
    expect(calledUrls()).toEqual(urls.slice(0, 6));
    expect(imgs[0].getAttribute('src')).toBeNull();

    // A fresh hydration after cancellation issues a new request for the URL
    // (the cancelled subscription no longer receives the old response).
    const retryResolvers: Array<(value: string | null) => void> = [];
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation(() => new Promise<string | null>((resolve) => {
      retryResolvers.push(resolve);
    }));
    document.body.innerHTML = renderMarkdownToHtml(`![retry](${remoteFor('cleanup-retry')})`);
    const retryImg = document.querySelector('img')!;
    const cancelRetry = hydrateRemoteImages(document.body);
    expect(retryResolvers).toHaveLength(1);
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    retryResolvers[0](PNG_DATA);
    await flushAsync();
    expect(retryImg.getAttribute('src')).toBe(PNG_DATA);
    cancelRetry();
  });

  it('prunes detached images and their queued URLs when another view hydrates', async () => {
    const oldUrls = Array.from({ length: 8 }, (_, i) => remoteFor(`detach-old-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    document.body.innerHTML = renderMarkdownToHtml(
      oldUrls.map((url, i) => `![old${i}](${url})`).join(' '),
    );
    const oldImgs = Array.from(document.querySelectorAll('img'));
    hydrateRemoteImages(document.body);
    const calledUrls = () =>
      vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url);
    expect(calledUrls()).toEqual(oldUrls.slice(0, 6));

    // Close/replace the old view without calling its cleanup; the new view's
    // hydration prunes detached old subscribers and old queued URLs.
    document.body.innerHTML = '';
    const newUrl = remoteFor('detach-new');
    const newRoot = document.createElement('div');
    newRoot.innerHTML = renderMarkdownToHtml(`![new](${newUrl})`);
    document.body.appendChild(newRoot);
    const newImg = newRoot.querySelector('img')!;
    const cancelNew = hydrateRemoteImages(newRoot);

    resolvers.get(oldUrls[0])!(PNG_DATA);
    await flushAsync();
    expect(calledUrls()).toEqual([...oldUrls.slice(0, 6), newUrl]);
    expect(oldImgs[0].getAttribute('src')).toBeNull();
    expect(calledUrls()).not.toContain(oldUrls[6]);

    resolvers.get(newUrl)!(PNG_DATA);
    await flushAsync();
    expect(newImg.getAttribute('src')).toBe(PNG_DATA);
    cancelNew();
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
  });

  it('bounds the pending URL queue and fails overflow images without poisoning the cache', async () => {
    const urls = Array.from({ length: 80 }, (_, i) => remoteFor(`bounded-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    document.body.innerHTML = renderMarkdownToHtml(
      urls.map((url, i) => `![b${i}](${url})`).join(' '),
    );
    const imgs = Array.from(document.querySelectorAll('img'));
    const cancel = hydrateRemoteImages(document.body);
    const calledUrls = () =>
      vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url);
    expect(calledUrls()).toEqual(urls.slice(0, 6));
    for (const overflow of imgs.slice(64)) {
      expect(overflow.getAttribute('data-vl-state')).toBe('failed');
      expect(overflow.getAttribute('data-vl-remote-src')).toBeNull();
      expect(overflow.getAttribute('src')).toBeNull();
    }
    cancel();
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    expect(calledUrls()).toEqual(urls.slice(0, 6));
  });

  it('shares dedup and the six-request limit between DOM hydration and preview resolution', async () => {
    const domUrls = Array.from({ length: 4 }, (_, i) => remoteFor(`shared-dom-${i}`));
    const previewUrls = [
      remoteFor('shared-preview-0'),
      domUrls[0],
      remoteFor('shared-preview-1'),
      remoteFor('shared-preview-2'),
    ];
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    document.body.innerHTML = renderMarkdownToHtml(
      domUrls.map((url, i) => `![d${i}](${url})`).join(' '),
    );
    const domImgs = Array.from(document.querySelectorAll('img'));
    const cancelDom = hydrateRemoteImages(document.body);
    const resolved = new Map<string, string>();
    const cancelPreview = resolveRemoteImages(previewUrls, (url, data) => {
      resolved.set(url, data);
    });
    const calledUrls = () =>
      vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url);
    expect(calledUrls()).toHaveLength(6);
    expect(calledUrls()).toEqual([...domUrls, previewUrls[0], previewUrls[2]]);
    expect(new Set(calledUrls()).size).toBe(6);

    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    // Preview URL 1 duplicates domUrls[0], so only the last preview URL is
    // queued and now starts in the freed slot.
    expect(calledUrls()).toEqual([
      ...domUrls,
      previewUrls[0],
      previewUrls[2],
      previewUrls[3],
    ]);
    expect(new Set(calledUrls()).size).toBe(7);
    for (const url of previewUrls) {
      if (resolvers.has(url)) resolvers.get(url)!(PNG_DATA);
    }
    await flushAsync();
    for (const url of previewUrls) expect(resolved.get(url)).toBe(PNG_DATA);
    expect(domImgs.every((img) => img.getAttribute('src') === PNG_DATA)).toBe(true);
    cancelDom();
    cancelPreview();
  });

  it('cancelRemote resolution ignores late responses and prunes queued URLs', async () => {
    const urls = Array.from({ length: 8 }, (_, i) => remoteFor(`resolve-cancel-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    vi.mocked(invoke).mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => {
        resolvers.set(url, resolve);
      });
    });
    const resolved: string[] = [];
    const cancel = resolveRemoteImages(urls, (url) => resolved.push(url));
    expect(vi.mocked(invoke).mock.calls).toHaveLength(6);
    cancel();
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_DATA);
    await flushAsync();
    expect(resolved).toEqual([]);
    expect(vi.mocked(invoke).mock.calls).toHaveLength(6);
    expect(vi.mocked(invoke).mock.calls.map(([, args]) => (args as { url: string }).url))
      .not.toContain(urls[6]);
  });
});

describe('Markdown link activation edge cases', () => {
  it('prevents default for nested/keyboard clicks and auxclick on safe and unsafe anchors', () => {
    const container = document.createElement('div');
    const unsafe = document.createElement('a');
    unsafe.href = 'javascript:alert(1)';
    unsafe.textContent = 'unsafe';
    const safe = document.createElement('a');
    safe.href = 'https://example.com/docs';
    const image = document.createElement('img');
    image.src = PNG;
    safe.appendChild(image);
    container.append(unsafe, safe);
    document.body.appendChild(container);

    const opened: string[] = [];
    const listener = (event: Event) =>
      activateMarkdownLink(event, (url) => opened.push(url));
    container.addEventListener('click', listener);
    container.addEventListener('auxclick', listener);

    const nestedClick = new MouseEvent('click', { bubbles: true, cancelable: true });
    image.dispatchEvent(nestedClick);
    expect(nestedClick.defaultPrevented).toBe(true);
    expect(opened).toEqual(['https://example.com/docs']);

    const keyboardUnsafe = new MouseEvent('click', {
      bubbles: true,
      cancelable: true,
      detail: 0,
    });
    unsafe.dispatchEvent(keyboardUnsafe);
    expect(keyboardUnsafe.defaultPrevented).toBe(true);
    expect(opened).toHaveLength(1);

    const middleClick = new MouseEvent('auxclick', {
      bubbles: true,
      cancelable: true,
      button: 1,
    });
    safe.dispatchEvent(middleClick);
    expect(middleClick.defaultPrevented).toBe(true);
    expect(opened).toEqual(['https://example.com/docs', 'https://example.com/docs']);

    const nonElementEvent = {
      target: null,
      preventDefault: vi.fn(),
    };
    activateMarkdownLink(nonElementEvent, (url) => opened.push(url));
    expect(nonElementEvent.preventDefault).not.toHaveBeenCalled();
    expect(opened).toHaveLength(2);

    container.removeEventListener('click', listener);
    container.removeEventListener('auxclick', listener);
    container.remove();
  });
});
