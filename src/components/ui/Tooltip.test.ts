// @vitest-environment jsdom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { Tooltip } from './Tooltip';

describe('Tooltip', () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    container.remove();
  });

  async function render(children: ReactNode) {
    await act(async () => {
      root.render(
        createElement(Tooltip, {
          content: 'Moves the pack up',
          delay: 0,
          children,
        }),
      );
    });
  }

  async function waitForTip() {
    await act(async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 5));
    });
  }

  it('opens on hover over a disabled control wrapper', async () => {
    await render(
      createElement(
        'span',
        { style: { display: 'flex' } },
        createElement(
          'button',
          { disabled: true, style: { pointerEvents: 'none' } },
          'Move up',
        ),
      ),
    );

    const wrapper = container.querySelector('.tooltip-trigger') as HTMLElement;
    await act(async () => {
      wrapper.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));
    });
    await waitForTip();

    const tip = document.querySelector('.tooltip-bubble--visible');
    expect(tip?.textContent).toBe('Moves the pack up');
    expect(tip?.getAttribute('role')).toBe('tooltip');
  });

  it('opens on keyboard focus and closes on blur', async () => {
    await render(createElement('button', { type: 'button' }, 'Move up'));

    const button = container.querySelector('button') as HTMLButtonElement;
    await act(async () => {
      button.focus();
    });
    await waitForTip();
    expect(document.querySelector('.tooltip-bubble--visible')?.textContent).toBe(
      'Moves the pack up',
    );

    await act(async () => {
      button.blur();
    });
    expect(document.querySelector('.tooltip-bubble--visible')).toBeNull();
  });
});
