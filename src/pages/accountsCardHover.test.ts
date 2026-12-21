// @ts-expect-error Node types are not part of the frontend TypeScript setup.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import accountsSource from './Accounts.tsx?raw';

const css = readFileSync(new URL('../index.css', import.meta.url), 'utf8');

function ruleBodies(selector: string): string[] {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`, 'g');
  return [...css.matchAll(re)].map((match) => match[1]);
}

describe('account card hover keeps pixel-art avatars crisp', () => {
  it('uses background feedback instead of translating or scaling the card', () => {
    const hover = ruleBodies('.account-card:hover').join('\n');
    const active = ruleBodies('.account-card:active').join('\n');
    const base = ruleBodies('.account-card').join('\n');

    expect(hover).not.toMatch(/\btransform\s*:/);
    expect(hover).not.toMatch(/\b(?:translate|scale)\s*\(/);
    expect(active).not.toMatch(/\btransform\s*:/);
    expect(base).not.toMatch(/transition\s*:[^;]*\btransform\b/);

    const pageHover = ruleBodies('.page--accounts .account-card:hover').join('\n');
    expect(pageHover).toContain('background:');
    expect(accountsSource).toContain('className="glass-card account-card"');
  });
});
