// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import { ModListPreview } from '../components/instances/ModListPreview';

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
  true;

const PNG_A = 'data:image/png;base64,AAAA';
const PNG_B = 'data:image/png;base64,BBBB';
const SVG_DATA = 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=';
const remoteFor = (name: string) => `https://images.example/preview-${name}.png`;

let container: HTMLDivElement;
let root: Root;

function srcDoc(): string {
  return container.querySelector('iframe')?.getAttribute('srcdoc') ?? '';
}

async function flush(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

async function mount(content: string, kind: 'markdown' | 'html' | 'text' = 'markdown') {
  await act(async () => {
    root.render(createElement(ModListPreview, { content, kind }));
    await Promise.resolve();
  });
}

function calledUrls(): string[] {
  return invokeMock.mock.calls
    .filter(([command]) => command === 'cmd_fetch_page_asset')
    .map(([, args]) => (args as { url: string }).url);
}

beforeEach(() => {
  invokeMock.mockReset();
  document.body.innerHTML = '';
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

describe('ModListPreview backend-only Markdown image hydration', () => {
  it('keeps remote Markdown images inert until validated backend data resolves', async () => {
    const remote = remoteFor('single');
    let resolveRequest!: (value: string | null) => void;
    invokeMock.mockImplementation(
      () => new Promise<string | null>((resolve) => { resolveRequest = resolve; }),
    );

    await mount(`![pic](${remote})`);
    const initial = srcDoc();
    expect(initial).toContain(`data-vl-remote-src="${remote}"`);
    expect(initial).not.toMatch(/\ssrc="https?:\/\//);
    expect(initial).not.toContain(PNG_A);
    expect(container.querySelector('iframe')?.getAttribute('sandbox')).toBe('');
    expect(calledUrls()).toEqual([remote]);

    resolveRequest(PNG_A);
    await flush();
    const hydrated = srcDoc();
    expect(hydrated).toContain(`src="${PNG_A}"`);
    expect(hydrated).not.toContain(`src="${remote}"`);
    expect(calledUrls()).toEqual([remote]);
  });

  it('never activates a forbidden backend response in the preview document', async () => {
    const remote = remoteFor('invalid');
    let resolveRequest!: (value: string | null) => void;
    invokeMock.mockImplementation(
      () => new Promise<string | null>((resolve) => { resolveRequest = resolve; }),
    );
    await mount(`![pic](${remote})`);
    resolveRequest(SVG_DATA);
    await flush();
    const doc = srcDoc();
    expect(doc).not.toContain('data:image/svg');
    expect(doc).not.toMatch(/\ssrc="https?:\/\//);
    expect(doc).not.toMatch(/\ssrc="/);
  });

  it('cancels/prunes old project work on content change and ignores stale responses', async () => {
    const oldUrls = Array.from({ length: 8 }, (_, i) => remoteFor(`old-${i}`));
    const newUrl = remoteFor('new');
    const resolvers = new Map<string, (value: string | null) => void>();
    invokeMock.mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => resolvers.set(url, resolve));
    });

    await mount(oldUrls.map((url, i) => `![old${i}](${url})`).join(' '));
    expect(calledUrls()).toEqual(oldUrls.slice(0, 6));

    await mount(`![new](${newUrl})`);
    expect(calledUrls()).toEqual(oldUrls.slice(0, 6));

    // Completing one old in-flight request frees a slot; the queued old URLs
    // from the closed project must be gone, so the new project goes next.
    resolvers.get(oldUrls[0])!(PNG_A);
    await flush();
    expect(calledUrls()).toEqual([...oldUrls.slice(0, 6), newUrl]);
    expect(calledUrls()).not.toContain(oldUrls[6]);
    expect(calledUrls()).not.toContain(oldUrls[7]);

    resolvers.get(newUrl)!(PNG_B);
    await flush();
    expect(srcDoc()).toContain(`src="${PNG_B}"`);
    expect(srcDoc()).not.toContain(PNG_A);

    // Late responses for the previous preview must not touch the new one.
    for (const url of oldUrls.slice(1, 6)) resolvers.get(url)!(PNG_A);
    await flush();
    expect(srcDoc()).toContain(`src="${PNG_B}"`);
    expect(srcDoc()).not.toContain(PNG_A);
    expect(srcDoc()).not.toContain(oldUrls[0]);
  });

  it('stops queued preview work when the dialog closes', async () => {
    const urls = Array.from({ length: 8 }, (_, i) => remoteFor(`close-${i}`));
    const resolvers = new Map<string, (value: string | null) => void>();
    invokeMock.mockImplementation((_cmd, args) => {
      const url = (args as { url: string }).url;
      return new Promise<string | null>((resolve) => resolvers.set(url, resolve));
    });
    await mount(urls.map((url, i) => `![close${i}](${url})`).join(' '));
    expect(calledUrls()).toEqual(urls.slice(0, 6));

    await act(async () => root.unmount());
    // Recreate for afterEach cleanup.
    root = createRoot(container);
    for (const resolve of Array.from(resolvers.values())) resolve(PNG_A);
    await flush();
    expect(calledUrls()).toEqual(urls.slice(0, 6));
    expect(calledUrls()).not.toContain(urls[6]);
    expect(calledUrls()).not.toContain(urls[7]);
  });
});
