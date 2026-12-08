import { afterEach, describe, expect, it } from 'vitest';
import { formatPlayTime, formatRelativeTime, t } from './index';
import { en } from './en';
import { ru } from './ru';
import { useLanguageStore } from '../../stores/languageStore';

const setLanguage = (language: 'en' | 'ru') =>
  useLanguageStore.setState({ language });

afterEach(() => setLanguage('en'));

describe('translation completeness', () => {
  it('provides a Russian string for every English key', () => {
    const missing = Object.keys(en).filter((key) => !(key in ru));
    expect(missing).toEqual([]);
  });
});

describe('CurseForge temporary unavailability message', () => {
  it('uses the required neutral wording in English and Russian', () => {
    setLanguage('en');
    expect(t('modpacks.curseforge_unavailable')).toBe(
      'CurseForge integration is temporarily unavailable while official API access is being arranged.',
    );
    setLanguage('ru');
    expect(t('modpacks.curseforge_unavailable')).toBe(
      'Интеграция CurseForge временно недоступна до получения официального доступа к API.',
    );
  });
});

describe('translation interpolation', () => {  it('treats replacement-pattern characters in values literally', () => {
    setLanguage('en');
    const value = t('install.progress', { prepared: '$&', total: "$' and $1" });
    expect(value).toContain('$&');
    expect(value).toContain("$' and $1");
    expect(value).not.toContain('{prepared}');
    expect(value).not.toContain('{total}');
  });
});

describe('resource pack priority tooltips', () => {
  it('describes the priority effect of both move buttons', () => {
    setLanguage('ru');
    expect(t('manager.move_up_priority')).toBe(
      'Перемещает ресурспак выше в списке, повышая его приоритет',
    );
    expect(t('manager.move_down_priority')).toBe(
      'Перемещает ресурспак ниже в списке, понижая его приоритет',
    );

    setLanguage('en');
    expect(t('manager.move_up_priority')).toContain('raising its priority');
    expect(t('manager.move_down_priority')).toContain('lowering its priority');
  });
});

describe('formatPlayTime', () => {
  it('formats hours and minutes in English', () => {
    expect(formatPlayTime(3661)).toBe('1 hour 1 minute');
    expect(formatPlayTime(7200)).toBe('2 hours');
    expect(formatPlayTime(59)).toBe('0 minutes');
  });

  it('uses Russian plural cases', () => {
    setLanguage('ru');
    expect(formatPlayTime(3661)).toBe('1 час 1 минуту');
    expect(formatPlayTime(2 * 3600 + 3 * 60)).toBe('2 часа 3 минуты');
    expect(formatPlayTime(5 * 3600)).toBe('5 часов');
    expect(formatPlayTime(11 * 3600 + 11 * 60)).toBe('11 часов 11 минут');
  });
});

describe('Ely.by fallback dialog strings', () => {
  it('switches the localized dialog text with the interface language', () => {
    setLanguage('en');
    expect(t('elyby_skins.error_title')).toBe('Could not prepare Ely.by skins');
    expect(t('elyby_skins.bypass')).toContain('without Ely.by');

    setLanguage('ru');
    expect(t('elyby_skins.error_title')).toBe('Не удалось подготовить скины Ely.by');
    expect(t('elyby_skins.bypass')).toContain('без поддержки Ely.by');
  });
});

describe('formatRelativeTime', () => {
  it('formats recent timestamps in English', () => {
    const now = Date.now();
    expect(formatRelativeTime(new Date(now - 5_000).toISOString())).toBe('just now');
    expect(formatRelativeTime(new Date(now - 3 * 60_000).toISOString())).toBe(
      '3 minutes ago',
    );
    expect(formatRelativeTime(new Date(now - 2 * 3_600_000).toISOString())).toBe(
      '2 hours ago',
    );
    expect(formatRelativeTime(new Date(now - 3 * 86_400_000).toISOString())).toBe(
      '3 days ago',
    );
  });

  it('formats Russian plural forms', () => {
    setLanguage('ru');
    const now = Date.now();
    expect(formatRelativeTime(new Date(now - 2 * 60_000).toISOString())).toBe(
      '2 минуты назад',
    );
    expect(formatRelativeTime(new Date(now - 5 * 60_000).toISOString())).toBe(
      '5 минут назад',
    );
    expect(formatRelativeTime(new Date(now - 11 * 3_600_000).toISOString())).toBe(
      '11 часов назад',
    );
  });
});
