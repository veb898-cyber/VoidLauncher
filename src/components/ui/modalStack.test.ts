// @vitest-environment jsdom
import { act, createElement, useEffect, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Modal } from './Modal';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Harness() {
  const [outerOpen, setOuterOpen] = useState(true);
  const [innerOpen, setInnerOpen] = useState(true);
  const [, setRevision] = useState(0);

  // Force a parent re-render after mount. The outer dialog receives a new
  // onClose identity, re-registers its window listener after the inner one and
  // must still ignore Escape once the inner dialog has handled it.
  useEffect(() => {
    setRevision(1);
  }, []);

  const inner = createElement(Modal, {
    open: innerOpen,
    onClose: () => setInnerOpen(false),
    title: 'Inner dialog',
    children: createElement('span', null, 'inner body'),
  });

  return createElement(Modal, {
    open: outerOpen,
    onClose: () => setOuterOpen(false),
    title: 'Outer dialog',
    children: [
      createElement('span', { key: 'outer-body' }, 'outer body'),
      inner,
    ],
  });
}

function dispatchEscape() {
  const event = new KeyboardEvent('keydown', {
    key: 'Escape',
    code: 'Escape',
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(event);
}

describe('Modal stacking', () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      callback(0);
      return 0;
    });
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    document.body.innerHTML = '';
    vi.unstubAllGlobals();
  });

  it('closes only the topmost dialog when both listen for Escape', () => {
    act(() => root.render(createElement(Harness)));

    expect(document.body.textContent).toContain('outer body');
    expect(document.body.textContent).toContain('inner body');

    act(() => dispatchEscape());

    expect(document.body.textContent).not.toContain('inner body');
    expect(document.body.textContent).toContain('outer body');
  });
});
