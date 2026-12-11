import { describe, expect, it } from 'vitest';
import accountsSource from './Accounts.tsx?raw';

describe('licensed-account capes', () => {
  it('does not add a native title tooltip to available cape tiles', () => {
    expect(accountsSource).not.toContain('title={c.alias}');
    expect(accountsSource).toContain("aria-label={c.alias || t('accounts.capes_title')}");
  });

  it('keeps the visible cape name and the other cape-actions tooltip intact', () => {
    expect(accountsSource).toContain('<span className="cape-alias">{c.alias || \'—\'}</span>');
    expect(accountsSource).toContain("title={t('accounts.cape_none')}");
  });
});
