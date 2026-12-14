// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  activateMarkdownLink,
  hydrateRemoteImages,
  isAllowedBackendRasterDataUrl,
  isAllowedInlineImageDataUrl,
  renderMarkdownToHtml,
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

  it('allows raster inline images but not inline SVG or non-image data URLs', () => {
    const png = parse(renderMarkdownToHtml(`![alt](${PNG})`));
    expect(png.querySelector('img')?.getAttribute('src')).toBe(PNG);

    for (const inline of [
      'data:image/jpeg;base64,AAAA',
      'data:image/gif;base64,AAAA',
      'data:image/webp;base64,AAAA',
    ]) {
      const doc = parse(renderMarkdownToHtml(`![alt](${inline})`));
      expect(doc.querySelector('img')?.getAttribute('src')).toBe(inline);
    }

    const svg = parse(renderMarkdownToHtml(`![alt](${SVG})`));
    expect(svg.querySelector('img')?.getAttribute('src') ?? null).toBeNull();

    const text = parse(renderMarkdownToHtml('![alt](data:text/html;base64,AAAA)'));
    expect(text.querySelector('img')?.getAttribute('src') ?? null).toBeNull();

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

describe('inert Markdown image hydration', () => {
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
    for (const data of [PNG_DATA, JPEG_DATA, GIF_DATA, WEBP_DATA]) {
      expect(isAllowedBackendRasterDataUrl(data)).toBe(true);
    }
    for (const data of [
      SVG_DATA,
      AVIF_DATA,
      'data:image/png;charset=utf-8;base64,AAAA',
      'data:image/png;base64,AAA',
      'data:image/png;base64,====',
      'data:image/png;base64,',
      'data:text/html;base64,AAAA',
    ]) {
      expect(isAllowedBackendRasterDataUrl(data), data).toBe(false);
    }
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

  it('rejects SVG and AVIF backend responses without restoring the URL', async () => {
    for (const [index, response] of [
      SVG_DATA,
      AVIF_DATA,
      'data:image/png;base64,AAA',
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
});
