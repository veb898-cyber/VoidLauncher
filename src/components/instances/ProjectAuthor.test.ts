// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { ProjectAuthor } from './ProjectAuthor';
import { useLanguageStore } from '../../stores/languageStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLDivElement | null = null;

afterEach(async () => {
  if (root) {
    await act(async () => {
      root?.unmount();
    });
  }
  container?.remove();
  root = null;
  container = null;
  useLanguageStore.setState({ language: 'en' });
});

async function render(author: string | null | undefined, language: 'en' | 'ru'): Promise<string> {
  useLanguageStore.setState({ language });
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(createElement(ProjectAuthor, { author, block: true }));
  });
  return container.textContent ?? '';
}

describe('ProjectAuthor', () => {
  it('renders the CurseForge author in English', async () => {
    expect(await render('Notch', 'en')).toBe('by Notch');
  });

  it('renders the Russian label', async () => {
    expect(await render('Notch', 'ru')).toBe('автор: Notch');
  });

  it('renders nothing for a missing or blank author', async () => {
    expect(await render(undefined, 'en')).toBe('');
    expect(await render(null, 'en')).toBe('');
    expect(await render('   ', 'en')).toBe('');
  });
});
