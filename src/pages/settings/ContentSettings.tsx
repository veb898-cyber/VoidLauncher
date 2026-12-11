import { Package } from 'lucide-react';
import { Toggle } from '../../components/ui/Toggle';
import { useT } from '../../lib/i18n';
import type { AppConfig } from '../../stores/settingsStore';
import type { UpdateConfig } from './types';

interface ContentSettingsProps {
  config: AppConfig;
  updateConfig: UpdateConfig;
}

/**
 * Compatibility preferences for downloaded mods. They are ordinary AppConfig
 * switches saved by the page's normal save button, and they only control the
 * pre-install/pre-update compatibility review. File checksums, archive safety
 * and metadata checks remain active regardless of these switches.
 */
export function ContentSettings({ config, updateConfig }: ContentSettingsProps) {
  const t = useT();

  const rows = [
    {
      id: 'check_mod_compatibility_on_install' as const,
      title: t('settings.mod_compat_install_title'),
      desc: t('settings.mod_compat_install_desc'),
      value: config.check_mod_compatibility_on_install,
    },
    {
      id: 'check_mod_compatibility_on_update' as const,
      title: t('settings.mod_compat_update_title'),
      desc: t('settings.mod_compat_update_desc'),
      value: config.check_mod_compatibility_on_update,
    },
  ];

  return (
    <section className="settings-section">
      <h2 className="settings-section__title">{t('settings.group_content')}</h2>
      <p className="settings-section__desc">{t('settings.content_intro')}</p>

      {rows.map((row) => (
        <div className="settings-row" data-setting-id={row.id} key={row.id}>
          <div className="settings-row__info">
            <div
              className="settings-row__title"
              style={{ display: 'flex', alignItems: 'center', gap: 8 }}
            >
              <Package size={16} aria-hidden color="var(--primary)" />
              {row.title}
            </div>
            <div className="settings-row__desc">{row.desc}</div>
            <div className="settings-row__note">{t('settings.mod_compat_note')}</div>
          </div>
          <div className="settings-row__control">
            <Toggle
              checked={row.value}
              onChange={(value) => updateConfig(row.id, value)}
              ariaLabel={row.title}
            />
          </div>
        </div>
      ))}
    </section>
  );
}
