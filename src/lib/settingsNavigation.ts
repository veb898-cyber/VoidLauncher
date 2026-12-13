/**
 * One-shot request to open Settings on a specific row.
 *
 * The launcher navigation only carries a page id, so a deep link to a setting
 * is handed over through this module. Settings consumes the request once the
 * configuration is rendered, selects General, scrolls the row into view and
 * focuses its control.
 */
export const FREETYPE_NOTIFICATIONS_SETTING_ID = 'freetype_vulnerability_notifications';

let pendingSettingId: string | null = null;

export function requestSettingsFocus(settingId: string): void {
  pendingSettingId = settingId;
}

export function consumeSettingsFocus(): string | null {
  const settingId = pendingSettingId;
  pendingSettingId = null;
  return settingId;
}
