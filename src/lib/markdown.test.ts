// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  activateMarkdownLink,
  renderMarkdownToHtml,
  safeExternalUrl,
} from './markdown';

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
    expect(remote.querySelector('img')?.getAttribute('src')).toBe(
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
