import { useT } from '../../lib/i18n';
import {
  buildCompatibilityExplanation,
  type CompatibilityExplanationTarget,
  type CompatibilityReviewContext,
} from '../../lib/installCompatibilityExplanation';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

interface Props {
  open: boolean;
  onClose: () => void;
  target: CompatibilityExplanationTarget | null;
  context: CompatibilityReviewContext;
}

function Paragraphs({ lines }: { lines: readonly string[] }) {
  return <>{lines.map((line, index) => <p key={`${index}-${line}`}>{line}</p>)}</>;
}

function BulletList({ lines }: { lines: readonly string[] }) {
  return <ul className="compatibility-info__list" role="list">
    {lines.map((line, index) => <li key={`${index}-${line}`}>
      <span className="compatibility-info__list-marker" aria-hidden="true">•</span>
      <span>{line}</span>
    </li>)}
  </ul>;
}

function AffectedMods({ mods }: { mods: ReturnType<typeof buildCompatibilityExplanation>['mods'] }) {
  const t = useT();
  if (mods.length === 0) {
    return <p className="compatibility-info__empty">{t('content.install_compat_modal_no_mods')}</p>;
  }
  return <ul className="compatibility-info__mods" role="list">
    {mods.map((mod) => <li key={mod.key} className="compatibility-info__mod">
      <span className="compatibility-info__mod-name">{mod.name}</span>
      <span className="compatibility-info__mod-meta">
        {mod.versions.length > 0
          ? mod.versions.join(', ')
          : t('content.install_compat_modal_unknown_version')}
        {' · '}
        {mod.roles.join(', ')}
      </span>
      {mod.change && <span className="compatibility-info__mod-change">{mod.change}</span>}
    </li>)}
  </ul>;
}

/**
 * Single explanation dialog for every compatibility row and metadata warning.
 * The compact review list owns one instance of this component; rows only pass
 * the selected target. Modal supplies the focus trap, Escape handling and
 * focus restoration, so this stays a read-only explanation.
 */
export function CompatibilityFindingModal({ open, onClose, target, context }: Props) {
  const t = useT();
  if (!target) return null;
  const explanation = buildCompatibilityExplanation(target, context, t);

  return <Modal
    open={open}
    onClose={onClose}
    title={explanation.title}
    maxWidth={720}
    fitContent
    dense
    footer={(
      <Button data-testid="compatibility-finding-close" variant="secondary" onClick={onClose}>
        {t('common.close')}
      </Button>
    )}
  >
    <div className="compatibility-info" data-testid="compatibility-finding-modal">
      <div className="compatibility-info__lead">
        <span className={`compatibility-info__badge compatibility-info__badge--${explanation.status}`}>
          {explanation.statusLabel}
        </span>
        <span className="compatibility-info__context">{explanation.contextLabel}</span>
      </div>

      <p className="compatibility-info__note">{explanation.statusNote}</p>

      <section className="compatibility-info__section">
        <h3>{t('content.install_compat_modal_found_title')}</h3>
        <Paragraphs lines={explanation.found} />
      </section>

      <section className="compatibility-info__section">
        <h3>{t('content.install_compat_modal_affected_title')}</h3>
        <AffectedMods mods={explanation.mods} />
      </section>

      <section className="compatibility-info__section">
        <h3>{t('content.install_compat_modal_why_title')}</h3>
        <BulletList lines={explanation.why} />
      </section>

      <section className="compatibility-info__section">
        <h3>{t('content.install_compat_modal_actions_title')}</h3>
        <BulletList lines={explanation.actions} />
      </section>
    </div>
  </Modal>;
}
