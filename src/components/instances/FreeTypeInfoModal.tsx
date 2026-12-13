import { openUrl } from '@tauri-apps/plugin-opener';
import {
  advisoryAffectedVersionsKey,
  advisoryConditionsKey,
  advisoryConfidenceKey,
  advisoryDescriptionKey,
  advisoryImpactKey,
  advisorySeverityKey,
  advisorySourceLabel,
  integrityStatusKey,
  mappingSourceKey,
  type FreeTypeNoticeKind,
  type FreeTypeReport,
} from '../../lib/freeTypeSecurity';
import { useT } from '../../lib/i18n';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

interface Props {
  open: boolean;
  onClose: () => void;
  report: FreeTypeReport;
  kind: FreeTypeNoticeKind;
  /** Optional deep link to the notification setting (vulnerability only). */
  onOpenSettings?: () => void;
}

function openSource(url: string) {
  void openUrl(url).catch(() => {});
}

function SourceLinks({ sources }: { sources: string[] }) {
  if (sources.length === 0) return null;
  return (
    <div className="security-info__links">
      {sources.map((url) => (
        <button
          key={url}
          type="button"
          className="btn btn--ghost btn--sm security-info__source-link"
          onClick={() => openSource(url)}
        >
          {advisorySourceLabel(url)}
        </button>
      ))}
    </div>
  );
}

function TechnicalDetails({ report }: { report: FreeTypeReport }) {
  const t = useT();
  return (
    <section className="security-info__technical">
      <h3>{t('instance_security.freetype_technical_title')}</h3>
      <dl className="security-info__meta">
        <dt>{t('instance_security.freetype_lwjgl_label')}</dt>
        <dd>{report.library_name ?? '—'}</dd>
        <dt>{t('instance_security.freetype_detected_version_label')}</dt>
        <dd>{report.freetype_version ?? '—'}</dd>
        <dt>{t('instance_security.freetype_integrity_label')}</dt>
        <dd>{t(integrityStatusKey(report.integrity))}</dd>
      </dl>
      <p>
        {t('instance_security.freetype_technical_mapping', {
          source: t(mappingSourceKey(report.mapping_source)),
        })}{' '}
        {t('instance_security.freetype_technical_sha1')}
      </p>
      {report.integrity_detail && (
        <p className="security-info__diagnostic">
          <strong>{t('instance_security.freetype_diagnostic_label')}:</strong>{' '}
          <code>{report.integrity_detail}</code>
        </p>
      )}
      {report.source_url && (
        <div className="security-info__links">
          <button
            type="button"
            className="btn btn--ghost btn--sm security-info__source-link"
            onClick={() => openSource(report.source_url as string)}
          >
            {t('instance_security.freetype_source_link')}
          </button>
        </div>
      )}
    </section>
  );
}

function VulnerabilityBody({ report, onOpenSettings }: { report: FreeTypeReport; onOpenSettings?: () => void }) {
  const t = useT();
  return (
    <>
      <p className="security-info__lead">{t('instance_security.freetype_what_body')}</p>

      <section className="security-info__section">
        <h3>{t('instance_security.freetype_found_title')}</h3>
        <p>
          {t('instance_security.freetype_found_intro', {
            version: report.freetype_version ?? '—',
            lwjgl: report.lwjgl_version ?? '—',
          })}
        </p>
        <div className="security-info__advisories">
          {report.advisories.map((advisory) => {
            const affectedKey = advisoryAffectedVersionsKey(advisory.id);
            return (
              <article className="security-info__advisory" key={advisory.id}>
                <div className="security-info__advisory-head">
                  <span className="security-info__advisory-id">{advisory.id}</span>
                  <span className={`security-info__badge security-info__badge--${advisory.severity}`}>
                    {t(advisorySeverityKey(advisory.severity))}
                    {' · '}
                    {t(advisoryConfidenceKey(advisory.confidence))}
                  </span>
                </div>
                <p>{t(advisoryDescriptionKey(advisory.id))}</p>
                <p>
                  <strong>{t('instance_security.freetype_impact_label')}:</strong>{' '}
                  {t(advisoryImpactKey(advisory.id))}
                  <br />
                  <strong>{t('instance_security.freetype_conditions_label')}:</strong>{' '}
                  {t(advisoryConditionsKey(advisory.id))}
                </p>
                <p className="security-info__versions">
                  <span>
                    <strong>{t('instance_security.freetype_affected_label')}:</strong>{' '}
                    {affectedKey ? t(affectedKey) : advisory.affected_versions}
                  </span>
                  <span>
                    <strong>{t('instance_security.freetype_fixed_label')}:</strong>{' '}
                    {advisory.fixed_version}
                  </span>
                </p>
                <SourceLinks sources={advisory.sources} />
              </article>
            );
          })}
        </div>
      </section>

      <p className="security-info__notifications">
        {t('instance_security.freetype_notifications_reminder')}
        {onOpenSettings && (
          <>
            {' '}
            <button
              type="button"
              onClick={onOpenSettings}
              aria-label={t('instance_security.freetype_notifications_open_settings_aria')}
            >
              {t('instance_security.freetype_notifications_open_settings')}
            </button>
          </>
        )}
      </p>

      <div className="security-info__columns">
        <section className="security-info__section">
          <h3>{t('instance_security.freetype_risk_actions_title')}</h3>
          <p>{t('instance_security.freetype_means_body')}</p>
          <ul className="security-info__list">
            <li>{t('instance_security.freetype_action_server_packs')}</li>
            <li>{t('instance_security.freetype_action_fonts')}</li>
            <li>{t('instance_security.freetype_action_update')}</li>
          </ul>
        </section>

        <TechnicalDetails report={report} />
      </div>
    </>
  );
}

function IntegrityBody({ report }: { report: FreeTypeReport }) {
  const t = useT();
  return (
    <>
      <section className="security-info__section">
        <h3>{t('instance_security.freetype_integrity_what_title')}</h3>
        <p>{t('instance_security.freetype_integrity_what_body')}</p>
      </section>

      <section className="security-info__section">
        <h3>{t('instance_security.freetype_integrity_means_title')}</h3>
        <p>{t('instance_security.freetype_integrity_means_body')}</p>
      </section>

      <section className="security-info__section">
        <h3>{t('instance_security.freetype_integrity_actions_title')}</h3>
        <ul className="security-info__list">
          <li>{t('instance_security.freetype_integrity_action_verify')}</li>
          <li>{t('instance_security.freetype_integrity_action_restore')}</li>
          <li>{t('instance_security.freetype_integrity_action_report')}</li>
        </ul>
      </section>

      <TechnicalDetails report={report} />
    </>
  );
}

/**
 * Read-only explanation opened from the compact instance security notice.
 * The main instance page stays small; all advisory, impact and technical
 * information lives here, inside the launcher's normal Modal (focus trap,
 * Escape, themed glass).
 */
export function FreeTypeInfoModal({ open, onClose, report, kind, onOpenSettings }: Props) {
  const t = useT();
  const title = kind === 'vulnerability'
    ? t('instance_security.modal_title_vulnerability')
    : t('instance_security.modal_title_integrity');
  const openSettings = onOpenSettings
    ? () => {
      onClose();
      onOpenSettings();
    }
    : undefined;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={title}
      maxWidth={760}
      fitContent
      dense
      footer={(
        <Button variant="secondary" onClick={onClose}>
          {t('common.close')}
        </Button>
      )}
    >
      <div className="security-info">
        {kind === 'vulnerability'
          ? <VulnerabilityBody report={report} onOpenSettings={openSettings} />
          : <IntegrityBody report={report} />}
      </div>
    </Modal>
  );
}
