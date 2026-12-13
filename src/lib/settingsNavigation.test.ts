import { beforeEach, describe, expect, it } from 'vitest';
import {
  FREETYPE_NOTIFICATIONS_SETTING_ID,
  consumeSettingsFocus,
  requestSettingsFocus,
} from './settingsNavigation';

describe('settings deep link', () => {
  beforeEach(() => {
    consumeSettingsFocus();
  });

  it('hands the requested setting id to Settings exactly once', () => {
    requestSettingsFocus(FREETYPE_NOTIFICATIONS_SETTING_ID);
    expect(consumeSettingsFocus()).toBe('freetype_vulnerability_notifications');
    expect(consumeSettingsFocus()).toBeNull();
  });

  it('keeps the expected FreeType setting id', () => {
    expect(FREETYPE_NOTIFICATIONS_SETTING_ID).toBe('freetype_vulnerability_notifications');
  });
});
