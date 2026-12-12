import { describe, expect, it } from 'vitest';
import accountsSource from './Accounts.tsx?raw';

describe('licensed-account capes', () => {
  it('does not add a native title tooltip to available cape tiles', () => {
    expect(accountsSource).not.toContain('title={c.alias}');
    expect(accountsSource).toContain("aria-label={c.alias || t('accounts.capes_title')}");
  });

  it('does not add a native title tooltip to the no-cape action either', () => {
    expect(accountsSource).not.toContain("title={t('accounts.cape_none')}");
    expect(accountsSource).toContain("aria-label={t('accounts.cape_none')}");
  });

  it('keeps the visible cape name', () => {
    expect(accountsSource).toContain('<span className="cape-alias">{c.alias || \'—\'}</span>');
    expect(accountsSource).toContain('<span className="cape-alias">{t(\'accounts.cape_none\')}</span>');
  });
});
