import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { HelpCircle, ShieldAlert } from 'lucide-react';
import { useT } from '../../lib/i18n';
import { freeTypeNoticeKind, type FreeTypeReport } from '../../lib/freeTypeSecurity';
import {
  FREETYPE_NOTIFICATIONS_SETTING_ID,
  requestSettingsFocus,
} from '../../lib/settingsNavigation';
import { useSettingsStore } from '../../stores/settingsStore';
import { Button } from '../ui/Button';
import { Tooltip } from '../ui/Tooltip';
import { FreeTypeInfoModal } from './FreeTypeInfoModal';

interface Props {
  instanceName: string;
  onNavigate?: (page: string) => void;
}

/**
 * Compact, read-only security notice for an installed instance.
 *
 * The instance page only gets one short line and a help button. All advisory,
 * impact and technical information lives in `FreeTypeInfoModal`; unknown,
 * unlisted and not-used states stay diagnostic-only and are not shown here.
 */
export function InstanceSecurityBanner({ instanceName, onNavigate }: Props) {
  const t = useT();
  const notificationsEnabled = useSettingsStore(
    (state) => state.config?.freetype_vulnerability_notifications ?? true,
  );
  const [report, setReport] = useState<FreeTypeReport | null>(null);
  const [infoOpen, setInfoOpen] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setReport(null);
    setFailed(false);
    setInfoOpen(false);
    void (async () => {
      try {
        const next = await invoke<FreeTypeReport>('cmd_check_instance_freetype_security', {
          instanceName,
        });
        if (!cancelled) setReport(next);
      } catch {
        // A failed check is a diagnostic state, not a vulnerability. The
        // backend retains the reason; the normal instance page stays quiet.
        if (!cancelled) setFailed(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [instanceName]);

  if (failed || !report) return null;
  const kind = freeTypeNoticeKind(report);
  if (!kind) return null;
  // The check above always runs. This preference only hides the user-facing
  // vulnerability notice; integrity mismatches stay visible.
  if (!notificationsEnabled && kind === 'vulnerability') return null;

  const vulnerable = kind === 'vulnerability';
  const title = t(
    vulnerable
      ? 'instance_security.notice_vulnerability'
      : 'instance_security.notice_integrity',
  );
  const openSettings = onNavigate
    ? () => {
      requestSettingsFocus(FREETYPE_NOTIFICATIONS_SETTING_ID);
      onNavigate('settings');
    }
    : undefined;
  const helpButton = (
    <Button
      size="sm"
      variant="ghost"
      className="btn--icon-only instance-security-notice__help"
      aria-label={t('instance_security.help_tooltip')}
      onClick={() => setInfoOpen(true)}
    >
      <HelpCircle size={15} aria-hidden />
    </Button>
  );

  return (
    <>
      <div
        role="status"
        aria-live="polite"
        className={`instance-security-notice${vulnerable ? '' : ' instance-security-notice--integrity'}`}
      >
        <ShieldAlert
          size={16}
          aria-hidden
          className="instance-security-notice__icon"
        />
        <span className="instance-security-notice__text">{title}</span>
        {infoOpen ? helpButton : (
          <Tooltip content={t('instance_security.help_tooltip')} side="left">
            {helpButton}
          </Tooltip>
        )}
      </div>
      <FreeTypeInfoModal
        open={infoOpen}
        onClose={() => setInfoOpen(false)}
        report={report}
        kind={kind}
        onOpenSettings={vulnerable ? openSettings : undefined}
      />
    </>
  );
}
