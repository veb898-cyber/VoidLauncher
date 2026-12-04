import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { en } from '../../lib/i18n/en';
import { ru } from '../../lib/i18n/ru';
import { t } from '../../lib/i18n';
import type { InstallCompatibility, InstallCompatibilityFinding, PreInstallFinding } from '../../lib/installCompatibilityContract';
import { InstallCompatibilityResults } from './InstallCompatibilityResults';

function finding(
  status: InstallCompatibilityFinding['status'],
  overrides: Partial<InstallCompatibilityFinding> = {},
): InstallCompatibilityFinding {
  return {
    code: 'dependency_requirement_mismatch',
    status,
    source: 'fabric.mod.json',
    basis: 'mod dependency details contain an internal identifier',
    explanation: 'The dependency cannot be satisfied by the installed version.',
    affectedFiles: ['Example Mod.jar'],
    affectedModIds: ['example_internal_id'],
    ...overrides,
  };
}

function renderResult(
  findings: InstallCompatibilityFinding[],
  preInstallComplete = true,
  includeMetadataWarning = false,
  preInstallFindings?: PreInstallFinding[],
  reportComplete = true,
): string {
  useLanguageStore.setState({ language: 'en' });
  const value: InstallCompatibility = {
    report: { complete: reportComplete, filesAnalyzed: 3, findings },
    snapshotFingerprint: 'sensitive-snapshot-hash',
    candidateMetadataWarnings: includeMetadataWarning
      ? [{ candidateName: 'Example Mod', candidateVersion: '1.0', issue: 'downloadOrChecksumFailed' }]
      : [],
    preInstallFindings: preInstallFindings ?? findings.map((item) => ({
      status: item.status,
      kind: item.code === 'loader_mismatch' ? 'loader' : 'dependency',
      reason: item.code,
      source: { name: 'Example Mod', role: 'candidate', versions: ['1.2'] },
      related: [{ name: 'Installed Library', role: 'installed', versions: ['2.0'] }],
      participants: [],
      requirement: '>= 2.0',
    })),
    preInstallComplete,
  };
  return renderToStaticMarkup(createElement(InstallCompatibilityResults, {
    preInstallComplete: value.preInstallComplete,
    preInstallFindings: value.preInstallFindings,
    candidateMetadataWarnings: value.candidateMetadataWarnings,
    allowConfirmedConflicts: false,
    onAllowConfirmedConflictsChange: () => {},
  }));
}

describe('InstallCompatibilityResults', () => {
  it('has Russian translations for every compatibility review label', () => {
    const keys = [
      'content.install_compat_status_confirmed',
      'content.install_compat_description_confirmed',
      'content.install_compat_status_potential',
      'content.install_compat_description_potential',
      'content.install_compat_status_incomplete',
      'content.install_compat_description_incomplete',
      'content.install_compat_description_potential_unknown',
      'content.install_compat_status_clear',
      'content.install_compat_description_clear',
      'content.install_compat_details',
      'content.install_compat_group_confirmed',
      'content.install_compat_group_potential',
      'content.install_compat_group_unknown',
      'content.install_compat_affected_mods',
      'content.install_compat_unverified_candidates',
      'content.install_compat_mod_reference',
      'content.install_compat_general_finding',
      'content.install_compat_reason_loader_mismatch',
      'content.install_compat_reason_unverified_range',
      'content.install_compat_override',
      'content.install_compat_kind_dependency',
      'content.install_compat_kind_loader',
      'content.install_compat_role_candidate',
      'content.install_compat_role_dependency',
      'content.install_compat_role_installed',
      'content.install_compat_title_duplicate',
      'content.install_compat_duplicate_explanation',
      'content.install_compat_unknown_general',
      'content.install_compat_unknown_reason_metadata_incomplete',
      'content.install_compat_unknown_reason_default',
      'content.install_compat_dependency_mismatch',
      'content.install_compat_unknown_version',
      'content.install_compat_missing_dependency',
      'content.install_compat_missing_dependency_potential',
      'content.install_compat_title_update',
      'content.install_compat_title_potential',
      'content.install_compat_title_incompatibility',
      'content.install_compat_action_update',
      'content.install_compat_action_selected',
      'content.install_compat_dependency_potential_installed',
      'content.install_compat_dependency_potential_selected',
      'content.install_compat_incompatibility_selected',
      'content.install_compat_incompatibility_installed',
      'content.install_compat_incompatibility_installed_source',
      'content.install_compat_incompatibility_mixed',
      'content.install_compat_incompatibility_potential',
      'content.install_compat_override_warning',
    ] as const;

    for (const key of keys) {
      expect(ru[key]).toBeTruthy();
      expect(ru[key]).not.toBe(en[key]);
    }
  });

  it('shows a concise confirmed-conflict status and keeps the explicit override', () => {
    const html = renderResult([finding('confirmed')]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Review the details below to see what needs to be updated or changed before installing.');
    expect(html).toContain('Continue installation despite this warning');
    expect(html).toContain('The mod may fail to launch or work incorrectly.');
    expect(html).toContain('type="checkbox"');
    expect(html).not.toContain('confirmed ·');
  });

  it('shows a potential-warning status without requiring an override', () => {
    const html = renderResult([finding('potential')]);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Signs of a possible compatibility problem were found, but it could not be confirmed.');
    expect(html).not.toContain('type="checkbox"');
  });

  it('shows structured loader findings without raw declaration details', () => {
    const html = renderResult([finding('potential', {
      code: 'loader_mismatch',
      explanation: 'This file declares ["Fabric"], while the instance uses Forge.',
      affectedModIds: [],
    })]);

    expect(html).toContain('This mod may not support the instance loader.');
    expect(html).not.toContain('Fabric');
    expect(html).not.toContain('declares');
  });

  it('does not show a clean status for unknown findings or an incomplete selected batch', () => {
    const unknown = renderResult([finding('unknown')]);
    const incomplete = renderResult([], false);
    const metadataUnavailable = renderResult([], true, true);

    expect(unknown).toContain('Could not fully check compatibility');
    expect(unknown).not.toContain('A compatibility problem is possible');
    expect(unknown).not.toContain('The mods may not work correctly together');
    expect(incomplete).toContain('Could not fully check compatibility');
    expect(metadataUnavailable).toContain('Could not fully check compatibility');
    expect(unknown).not.toContain('No conflicts found');
    expect(incomplete).not.toContain('No conflicts found');
  });

  it('ignores missing metadata of an installed mod that is not in the selected batch', () => {
    const installedOnly: InstallCompatibilityFinding = {
      code: 'metadata_incomplete',
      status: 'unknown',
      source: 'jar-descriptor',
      basis: 'descriptor unavailable',
      explanation: 'An already-installed file could not be parsed.',
      affectedFiles: ['old-installed.jar'],
      affectedModIds: [],
    };
    // The global report is incomplete because of that old file, but the
    // selected candidate itself was fully checked.
    const html = renderResult([installedOnly], true, false, [], false);

    expect(html).toContain('No known compatibility problems found');
    expect(html).not.toContain('Could not fully check compatibility');
  });

  it('shows incomplete when the selected candidate has no usable metadata', () => {
    const candidateUnknown: PreInstallFinding = {
      status: 'unknown', kind: 'metadata', reason: 'metadata_incomplete',
      source: { name: 'Selected Mod', role: 'candidate', versions: ['1.0'] },
      related: [], participants: [], requirement: null,
    };
    const html = renderResult([], false, false, [candidateUnknown]);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('No known compatibility problems found');
  });

  it('shows an incomplete status when only pre-install findings are unknown', () => {
    const unknown: PreInstallFinding = {
      status: 'unknown', reason: 'metadata_incomplete', kind: 'metadata',
      source: { name: 'Unknown Candidate', role: 'candidate', versions: ['1.0'] },
      related: [], participants: [], requirement: null,
    };
    const html = renderResult([], true, false, [unknown]);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('No known compatibility problems found');
  });

  it('shows a clean status only when the completed report has no findings', () => {
    const html = renderResult([]);

    expect(html).toContain('No known compatibility problems found');
    expect(html).toContain('The selected mods passed checks for known conflicts with installed mods.');
  });

  it('shows the actionable version mismatch before any optional details', () => {
    const html = renderResult([
      finding('confirmed', { affectedFiles: ['Example Mod.jar'] }),
      finding('confirmed', { affectedFiles: ['Another Mod.jar'] }),
    ]);

    expect(html).not.toContain('<details class="content-compatibility-review__details"');
    expect(html).not.toContain('More details');
    expect(html).toContain('Example Mod requires Installed Library version &gt;= 2.0 or a compatible version, but 2.0 is installed.');
    expect(html).toContain('Update Installed Library');
    expect(html).toContain('Update Installed Library or choose a different version of Example Mod.');
    expect(html.indexOf('Example Mod requires Installed Library')).toBeGreaterThan(-1);
    expect(html.match(/Example Mod requires Installed Library/g)).toHaveLength(1);
    expect(html).not.toContain('Related to:');
    expect(html).not.toContain('Involved mods:');
    expect(html).not.toContain('example_internal_id');
    expect(html).not.toContain('dependency_requirement_mismatch');
    expect(html).not.toContain('sensitive-snapshot-hash');
    expect(html).not.toContain('mod dependency details contain an internal identifier');
  });

  it('explains the real Sodium Extra to Sodium version mismatch in English and Russian without Voxy', () => {
    const relation: PreInstallFinding = {
      status: 'confirmed',
      reason: 'dependency_version_mismatch',
      kind: 'dependency',
      source: { name: 'Sodium Extra', role: 'candidate', versions: ['1.0'] },
      related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2+mc26.3'] }],
      participants: [
        { name: 'Sodium Extra', role: 'candidate', versions: ['1.0'] },
        { name: 'Sodium', role: 'installed', versions: ['0.9.2+mc26.3'] },
        { name: 'Voxy', role: 'installed', versions: ['0.2.20'] },
      ],
      requirement: '0.9.4-beta.2+mc26.3',
    };
    const reportFinding = finding('confirmed');
    const english = renderResult([reportFinding], true, false, [relation]);
    expect(english).toContain('Update Sodium');
    expect(english).toContain('Sodium Extra requires Sodium version 0.9.4-beta.2+mc26.3 or a compatible version, but 0.9.2+mc26.3 is installed.');
    expect(english).toContain('Update Sodium or choose a different version of Sodium Extra.');
    expect(english).not.toContain('Voxy');

    useLanguageStore.setState({ language: 'ru' });
    expect(t('content.install_compat_title_update', { name: 'Sodium' })).toBe('Нужно обновить Sodium');
    expect(t('content.install_compat_dependency_mismatch', {
      source: 'Sodium Extra', target: 'Sodium', required: '0.9.4-beta.2+mc26.3', installed: '0.9.2+mc26.3',
    })).toBe('Sodium Extra требует Sodium версии 0.9.4-beta.2+mc26.3 или совместимой, но установлена версия 0.9.2+mc26.3.');
    expect(t('content.install_compat_action_update', { target: 'Sodium', source: 'Sodium Extra' }))
      .toBe('Обновите Sodium или выберите другую версию Sodium Extra.');
  });

  it('ignores findings that only concern already-installed files', () => {
    // Installed-only problems are reported by the instance diagnostics, not by
    // this batch review: they must not create a headline, an override or an
    // install block for a clean candidate.
    const html = renderResult([finding('confirmed')], true, false, []);
    expect(html).toContain('No known compatibility problems found');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
    expect(html).not.toContain('Example Mod (1.2)');
    expect(html).not.toContain('More details');
  });

  it('does not let an installed-only potential finding turn unknown candidates into a conflict', () => {
    const emf = { name: '[EMF] Entity Model Features', role: 'candidate' as const, versions: ['2.0.4'] };
    const etf = { name: '[ETF] Entity Texture Features', role: 'dependency' as const, versions: ['6.0.3'] };
    const unknownFindings: PreInstallFinding[] = [
      {
        status: 'unknown', reason: 'dependency_version_unverified', kind: 'dependency',
        source: emf, related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'some-range',
      },
      {
        status: 'unknown', reason: 'environment_version_unknown', kind: 'other',
        source: emf, related: [], participants: [], requirement: null,
      },
      {
        status: 'unknown', reason: 'dependency_version_unverified', kind: 'dependency',
        source: etf, related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'some-range',
      },
      {
        status: 'unknown', reason: 'environment_version_unknown', kind: 'other',
        source: etf, related: [], participants: [], requirement: null,
      },
    ];
    // `mod_disabled` is what the analyzer reports for an installed disabled
    // file; the report is also incomplete because of the unknown candidates.
    const html = renderResult([finding('potential', { code: 'mod_disabled' })], false, false, unknownFindings);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('A compatibility problem is possible');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
    expect(html.match(/\[EMF\] Entity Model Features/g)).toHaveLength(1);
    expect(html.match(/\[ETF\] Entity Texture Features/g)).toHaveLength(1);
  });

  it('lists one unknown candidate once without repeating technical causes', () => {
    const html = renderResult([], false, false, [
      {
        status: 'unknown', reason: 'dependency_version_unverified', kind: 'dependency',
        source: { name: 'EMF', role: 'candidate', versions: ['2.0'] },
        related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'some-range',
      },
      {
        status: 'unknown', reason: 'environment_version_unknown', kind: 'other',
        source: { name: 'EMF', role: 'candidate', versions: ['2.0'] },
        related: [], participants: [], requirement: null,
      },
      {
        status: 'unknown', reason: 'metadata_incomplete', kind: 'metadata',
        source: { name: 'EMF', role: 'candidate', versions: ['2.0'] },
        related: [], participants: [], requirement: null,
      },
    ]);

    // One section-level explanation, one row for the candidate, no per-finding
    // technical reason repeated for every unknown cause.
    expect(html.match(/There is not enough information about some mods\. This does not mean they are incompatible\./g)).toHaveLength(1);
    expect(html.match(/EMF/g)).toHaveLength(1);
    expect(html).toContain('selected');
    expect(html).not.toContain('could not confirm whether this mod supports the instance');
    expect(html).not.toContain('could not check this mod&#x27;s Minecraft version requirement');
    expect(html).not.toContain('environment_version_unknown');
    expect(html).not.toContain('Sodium');
  });

  it('does not describe an unconfirmed dependency as a proven version mismatch', () => {
    const html = renderResult([finding('potential')], true, false, [
      { status: 'potential', reason: 'dependency_version_unverified', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: ['1'] }, related: [{ name: 'Library B', role: 'installed', versions: ['2'] }], participants: [], requirement: '>= 3' },
    ]);
    expect(html).toContain('Compatibility needs checking');
    expect(html).toContain('We could not confirm whether the installed version (2) will work.');
    expect(html).not.toContain('but 2 is installed');
    expect(html).not.toContain('Update Library B');
    expect(html).not.toContain('choose a different version of Mod A');
  });

  it('explains two selected incompatible mods without recommending an update', () => {
    const html = renderResult([finding('confirmed')], true, false, [{
      status: 'confirmed',
      reason: 'dependency_version_mismatch',
      kind: 'incompatibility',
      source: { name: 'Mod A', role: 'candidate', versions: ['1'] },
      related: [{ name: 'Mod B', role: 'candidate', versions: ['2'] }],
      participants: [],
      requirement: null,
    }]);
    expect(html).toContain('These mods are marked as incompatible');
    expect(html).toContain('Both Mod A and Mod B are selected for installation and are marked as incompatible.');
    expect(html).toContain('Both Mod A and Mod B are selected for installation');
    expect(html).not.toContain('installed');
    expect(html).not.toContain('Update Mod');
  });

  it('describes a potential mod incompatibility as unconfirmed', () => {
    const html = renderResult([finding('potential')], true, false, [{
      status: 'potential',
      reason: 'dependency_version_unverified',
      kind: 'incompatibility',
      source: { name: 'Mod A', role: 'candidate', versions: ['1'] },
      related: [{ name: 'Mod B', role: 'candidate', versions: ['2'] }],
      participants: [],
      requirement: null,
    }]);
    expect(html).toContain('Compatibility needs checking');
    expect(html).toContain('may not work together, but this could not be confirmed');
    expect(html).not.toContain('marked as incompatible');
    expect(html).not.toContain('Update Mod');
  });

  it('keeps independent dependency relations separate and renders unknown without a guessed target', () => {
    const html = renderResult([
      finding('confirmed'),
      finding('confirmed'),
    ], true, false, [
      { status: 'confirmed', reason: 'dependency_version_mismatch', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: ['1'] }, related: [{ name: 'Mod B', role: 'installed', versions: ['2'] }], participants: [], requirement: '>= 3' },
      { status: 'confirmed', reason: 'dependency_version_mismatch', kind: 'dependency', source: { name: 'Mod C', role: 'candidate', versions: ['1'] }, related: [{ name: 'Mod D', role: 'candidate', versions: ['2'] }], participants: [], requirement: '>= 4' },
    ]);
    expect(html).toContain('Mod A requires Mod B');
    expect(html).toContain('Mod C needs Mod D');
    expect(html).toContain('Choose compatible versions of both mods.');
    expect(html).not.toContain('Mod A requires Mod D');
    expect(html).not.toContain('Mod C requires Mod B');

    const unknown = renderResult([finding('unknown')], true, false, [
      { status: 'unknown', reason: 'metadata_incomplete', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: [] }, related: [], participants: [], requirement: null },
    ]);
    expect(unknown).toContain('Could not fully check compatibility');
    expect(unknown).toContain('Mod A');
    expect(unknown).toContain('selected');
    expect(unknown).not.toContain('requires Installed Library');
    expect(unknown).not.toContain('Update ');
  });

  it('describes a missing required dependency without inventing a provider pair', () => {
    const html = renderResult([finding('confirmed')], true, false, [
      { status: 'confirmed', reason: 'dependency_version_mismatch', kind: 'missingDependency', source: { name: 'Mod A', role: 'candidate', versions: ['1'] }, related: [], participants: [], requirement: '>= 2' },
    ]);
    expect(html).toContain('Mod A needs another mod to work, but its name is missing from the mod data. It is neither installed nor selected for this installation.');
    expect(html).not.toContain('Installed Library');
    expect(html).not.toContain('Update ');
    expect(html).not.toContain('internal');
  });

  it('does not state that a required mod is missing when the analysis is only potential', () => {
    const html = renderResult([finding('potential')], true, false, [{
      status: 'potential',
      reason: 'dependency_version_unverified',
      kind: 'missingDependency',
      source: { name: 'Mod A', role: 'candidate', versions: ['1'] },
      related: [],
      participants: [],
      requirement: null,
    }]);
    expect(html).toContain('Compatibility needs checking');
    expect(html).toContain('Mod A may need another mod to work, but the available information is not enough to confirm whether it is missing.');
    expect(html).not.toContain('A required mod is missing');
    expect(html).not.toContain('Update ');
  });

  it('shows candidate verification warnings only inside the collapsed details', () => {
    const html = renderResult([], true, true);

    expect(html).toContain('Example Mod');
    expect(html).toContain('More details');
    expect(html).not.toContain('No known compatibility problems found');
  });

  it('renders repeated EMF and ETF unknown findings once per mod while retaining different causes', () => {
    const emf = { name: '[EMF] Entity Model Features', role: 'candidate' as const, versions: ['2.0'] };
    const etf = { name: '[ETF] Entity Texture Features', role: 'dependency' as const, versions: ['6.0'] };
    const makeUnknown = (source: typeof emf | typeof etf, reason: string): PreInstallFinding => ({
      status: 'unknown', kind: 'metadata', reason, source, related: [], participants: [], requirement: null,
    });
    const html = renderResult([finding('unknown')], true, false, [
      makeUnknown(emf, 'metadata_incomplete'), makeUnknown(emf, 'metadata_incomplete'),
      makeUnknown(etf, 'metadata_incomplete'), makeUnknown(etf, 'metadata_incomplete'),
      makeUnknown(emf, 'mod_identity_unknown'),
    ]);

    expect(html).toContain('Could not fully check compatibility');
    expect(html.match(/\[EMF\] Entity Model Features/g)).toHaveLength(1);
    expect(html.match(/\[ETF\] Entity Texture Features/g)).toHaveLength(1);
    expect(html).toContain('will be installed as a dependency');
    expect(html).not.toContain('metadata_incomplete');
    expect(html).not.toContain('mod_identity_unknown');
  });

  it('renders the EMF and ETF batch as one shared cause with a compact role list', () => {
    const emf = { name: '[EMF] Entity Model Features', role: 'candidate' as const, versions: ['2.0.4'] };
    const etf = { name: '[ETF] Entity Texture Features', role: 'dependency' as const, versions: ['6.0.3'] };
    const unknown = (source: typeof emf | typeof etf, reason: string, kind: PreInstallFinding['kind']): PreInstallFinding => ({
      status: 'unknown', kind, reason, source,
      related: kind === 'dependency' ? [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }] : [],
      participants: [], requirement: kind === 'dependency' ? 'some-range' : '>=21',
    });
    const html = renderResult([], false, false, [
      unknown(emf, 'dependency_version_unverified', 'dependency'),
      unknown(emf, 'environment_version_unknown', 'other'),
      unknown(etf, 'dependency_version_unverified', 'dependency'),
      unknown(etf, 'environment_version_unknown', 'other'),
    ]);

    expect(html).toContain('Could not fully check compatibility');
    expect(html.match(/There is not enough information about some mods\. This does not mean they are incompatible\./g)).toHaveLength(1);
    expect(html).not.toContain('<h4>Could not verify</h4>');
    expect(html.match(/\[EMF\] Entity Model Features/g)).toHaveLength(1);
    expect(html.match(/\[ETF\] Entity Texture Features/g)).toHaveLength(1);
    expect(html).toContain('[EMF] Entity Model Features — selected');
    expect(html).toContain('[ETF] Entity Texture Features — will be installed as a dependency');
    expect(html).not.toContain('Sodium');
    expect(html).not.toContain('dependency_version_unverified');
    expect(html).not.toContain('environment_version_unknown');
  });

  it('explains a confirmed duplicate-ID group and shows each participant role once', () => {
    const participants = [
      { name: 'VeinMiner', role: 'candidate' as const, versions: ['1.0'] },
      { name: 'Plasmo Voice', role: 'installed' as const, versions: ['2.0'] },
      { name: 'Async', role: 'installed' as const, versions: ['1.0'] },
    ];
    const duplicate: PreInstallFinding = {
      status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id', source: null,
      related: [], participants, requirement: null,
    };
    const html = renderResult([finding('confirmed')], true, false, [duplicate, duplicate]);

    expect(html.match(/Several mods use the same internal identifier/g)).toHaveLength(1);
    expect(html).toContain('The Minecraft loader uses this identifier to tell mods apart.');
    expect(html).toContain('If different mods share it, a conflict may occur when the game starts.');
    for (const name of ['VeinMiner', 'Plasmo Voice', 'Async']) expect(html.match(new RegExp(name, 'g'))).toHaveLength(1);
    expect(html).toContain('selected');
    expect(html).toContain('installed');
    expect(html).not.toContain('duplicate_mod_id');
    expect(html).toContain('class="content-compatibility-review__participants"');
    expect(html).toContain('class="content-compatibility-review__participants" role="list"');
    expect(html).toContain('class="content-compatibility-review__list-marker" aria-hidden="true">•</span>');
    expect(html).toContain('class="content-compatibility-review__participant-label"');
  });

  it('shows Not Enough Animations as a compact unknown next to a duplicate-ID problem', () => {
    const duplicate: PreInstallFinding = {
      status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id', source: null,
      related: [], requirement: null,
      participants: [
        { name: 'Not Enough Animations', role: 'candidate', versions: ['1.7.4'] },
        { name: 'Another Installed Mod', role: 'installed', versions: ['1.0'] },
      ],
    };
    const unknown: PreInstallFinding = {
      status: 'unknown', kind: 'metadata', reason: 'metadata_incomplete',
      source: { name: 'Not Enough Animations', role: 'candidate', versions: ['1.7.4'] },
      related: [], participants: [], requirement: null,
    };
    const html = renderResult([], false, false, [duplicate, unknown]);

    expect(html).toContain('data-status="potential"');
    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('A potential problem was found. Some mods also could not be checked for compatibility.');
    expect(html).toContain('<h4>Possible problems</h4>');
    expect(html).toContain('<h4>Could not verify</h4>');
    // Once in the duplicate participants, once in the compact unknown list.
    expect(html.match(/Not Enough Animations/g)).toHaveLength(2);
    expect(html).toContain('Not Enough Animations (1.7.4) — selected');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('treats a confirmed duplicate identifier as a potential launch risk, not a confirmed incompatibility', () => {
    const participants = [
      { name: 'VeinMiner', role: 'candidate' as const, versions: ['1.0'] },
      { name: 'Plasmo Voice', role: 'installed' as const, versions: ['2.0'] },
      { name: 'Async', role: 'installed' as const, versions: ['1.0'] },
    ];
    const html = renderResult([finding('confirmed', { code: 'duplicate_mod_id' })], true, false, [{
      status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id', source: null,
      related: [], participants, requirement: null,
    }]);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Several mods use the same internal identifier');
    expect(html).toContain('If different mods share it, a conflict may occur when the game starts');
    expect(html).not.toContain('type="checkbox"');
    expect(html).not.toContain('Incompatibility found');
  });

  it('ignores a report-only duplicate identifier that concerns installed files only', () => {
    const html = renderResult([finding('confirmed', { code: 'duplicate_mod_id' })], true, false, []);

    expect(html).toContain('No known compatibility problems found');
    expect(html).not.toContain('A compatibility problem is possible');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('shows duplicate-ID risk and unknown information together without requiring an override, even when unrelated installed files have a confirmed problem', () => {
    const html = renderResult([
      finding('confirmed', { code: 'missing_dependency', affectedFiles: ['brokenlib.jar'] }),
    ], true, false, [
      {
        status: 'confirmed', reason: 'duplicate_mod_id', kind: 'duplicate', source: null,
        related: [], participants: [
          { name: 'VeinMiner', role: 'candidate', versions: ['2.0'] },
          { name: 'Async', role: 'installed', versions: ['0.1'] },
        ], requirement: null,
      },
      {
        status: 'unknown', reason: 'dependency_version_unverified', kind: 'dependency',
        source: { name: 'VeinMiner', role: 'candidate', versions: ['2.0'] },
        related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'some-range',
      },
    ]);

    expect(html).toContain('data-status="potential"');
    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Could not verify');
    expect(html).toContain('Several mods use the same internal identifier');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('keeps a confirmed finding of any kind visible before the override', () => {
    const html = renderResult([], true, false, [{
      status: 'confirmed', reason: 'loader_dependency_mismatch', kind: 'loader',
      source: { name: 'Selected Mod', role: 'candidate', versions: ['1.0'] },
      related: [], participants: [], requirement: null,
    }]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('type="checkbox"');
    // The blocking finding may not hide inside the collapsed details.
    const details = html.indexOf('<details class="content-compatibility-review__details"');
    const loaderFinding = html.indexOf('This mod may not support the instance loader.');
    expect(loaderFinding).toBeGreaterThan(-1);
    expect(details === -1 || loaderFinding < details).toBe(true);
  });

  it('shows duplicate-ID risk and unknown information together without requiring an override', () => {
    const html = renderResult([
      finding('confirmed', { code: 'duplicate_mod_id' }),
      finding('unknown', { code: 'metadata_incomplete' }),
    ], true, false, [
      {
        status: 'confirmed', reason: 'duplicate_mod_id', kind: 'duplicate', source: null,
        related: [], participants: [
          { name: 'Mod A', role: 'candidate', versions: ['1.0'] },
          { name: 'Mod B', role: 'installed', versions: ['2.0'] },
        ], requirement: null,
      },
      {
        status: 'unknown', reason: 'metadata_incomplete', kind: 'metadata',
        source: { name: 'Mod C', role: 'candidate', versions: ['1.0'] },
        related: [], participants: [], requirement: null,
      },
    ]);

    expect(html).toContain('data-status="potential"');
    expect(html).toContain('A potential problem was found. Some mods also could not be checked for compatibility.');
    expect(html).toContain('Could not verify');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('prioritizes confirmed pre-install findings over unknown report findings', () => {
    const preInstallConfirmed: PreInstallFinding = {
      status: 'confirmed', reason: 'dependency_version_mismatch', kind: 'dependency',
      source: { name: 'Candidate Mod', role: 'candidate', versions: ['1.0'] },
      related: [{ name: 'Installed Library', role: 'installed', versions: ['1.0'] }],
      participants: [], requirement: '2.0',
    };
    const preInstallUnknown: PreInstallFinding = {
      status: 'unknown', reason: 'metadata_incomplete', kind: 'metadata',
      source: { name: 'Unknown Candidate', role: 'candidate', versions: ['1.0'] },
      related: [], participants: [], requirement: null,
    };
    const html = renderResult([finding('unknown')], true, false, [preInstallConfirmed, preInstallUnknown]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('aria-label="Could not verify"');
    expect(html).toContain('Unknown Candidate');
    expect(html).toContain('selected');
  });

  it('places confirmed, potential duplicate-ID risk, and unknown findings in separate groups', () => {
    const html = renderResult([
      finding('confirmed'),
      finding('potential', { code: 'dependency_requirement_unverified' }),
      finding('unknown'),
      finding('confirmed', { code: 'duplicate_mod_id' }),
    ], true, false, [
      { status: 'confirmed', reason: 'dependency_version_mismatch', kind: 'dependency', source: { name: 'Sodium Extra', role: 'candidate', versions: ['1.0'] }, related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }], participants: [], requirement: '0.9.4' },
      { status: 'confirmed', reason: 'duplicate_mod_id', kind: 'duplicate', source: null, related: [], participants: [{ name: 'VeinMiner', role: 'candidate', versions: ['1.0'] }, { name: 'Plasmo Voice', role: 'installed', versions: ['2.0'] }], requirement: null },
      { status: 'potential', reason: 'dependency_version_unverified', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: ['1.0'] }, related: [{ name: 'Mod B', role: 'installed', versions: ['2.0'] }], participants: [], requirement: '>= 3' },
      { status: 'unknown', reason: 'metadata_incomplete', kind: 'metadata', source: { name: 'ETF', role: 'dependency', versions: ['1.0'] }, related: [], participants: [], requirement: null },
    ]);

    expect(html.match(/<h4>Confirmed conflicts<\/h4>/g)).toHaveLength(1);
    expect(html.match(/<h4>Possible problems<\/h4>/g)).toHaveLength(1);
    expect(html.match(/<h4>Could not verify<\/h4>/g)).toHaveLength(1);
    expect(html).toContain('Incompatibility found');
    expect(html).toContain('ETF');
    expect(html).toContain('will be installed as a dependency');
  });

  it('collapses internal unknown causes and does not show unverified version ranges', () => {
    const html = renderResult([finding('unknown')], true, false, [{
      status: 'unknown', kind: 'dependency', reason: 'environment_version_unknown',
      source: { name: 'Mod A', role: 'candidate', versions: ['1.0'] },
      related: [{ name: 'Library', role: 'installed', versions: [] }], participants: [], requirement: '~26.3',
    }, {
      status: 'unknown', kind: 'dependency', reason: 'metadata_incomplete',
      source: { name: 'Mod A', role: 'candidate', versions: ['1.0'] },
      related: [], participants: [], requirement: '>=25',
    }]);

    expect(html.match(/There is not enough information about some mods\. This does not mean they are incompatible\./g)).toHaveLength(1);
    expect(html.match(/Mod A/g)).toHaveLength(1);
    expect(html).not.toContain('~26.3');
    expect(html).not.toContain('&gt;=25');
    expect(html).not.toContain('environment_version_unknown');
    expect(html).not.toContain('metadata_incomplete');
    expect(html).not.toContain('Library');
  });

  it('uses a safe localized name when the analyzer has no display name', () => {
    const html = renderResult([finding('unknown')], true, false, [{
      status: 'unknown', kind: 'metadata', reason: 'mod_identity_unknown',
      source: { name: '', role: 'candidate', versions: [] }, related: [], participants: [], requirement: null,
    }]);

    expect(html).toContain('Unknown mod');
    expect(html).toContain('selected');
    expect(html).not.toContain('planned:');
  });

  it('separates possible conflicts from unknown checks and preserves confirmed priority', () => {
    const potentialAndUnknown = renderResult([finding('potential'), finding('unknown')]);
    expect(potentialAndUnknown).toContain('A compatibility problem is possible');
    expect(potentialAndUnknown).toContain('A potential problem was found. Some mods also could not be checked for compatibility.');

    const confirmedAndUnknown = renderResult([finding('confirmed'), finding('unknown')]);
    expect(confirmedAndUnknown).toContain('Incompatibility found');
    expect(confirmedAndUnknown).toContain('Could not verify');
    expect(confirmedAndUnknown).toContain('Example Mod');
  });

  // Analyzer output captured from `analyze_install_candidates` with real JARs.
  it('shows an unknown-only batch as incomplete even when installed files have their own potential finding', () => {
    const unknownOnly: PreInstallFinding[] = [
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: { name: '[EMF] Entity Model Features', role: 'candidate', versions: ['2.0.4'] },
        related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'not-a-range',
      },
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: { name: '[ETF] Entity Texture Features', role: 'dependency', versions: ['6.0.3'] },
        related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'not-a-range',
      },
      {
        status: 'unknown', kind: 'other', reason: 'environment_version_unknown',
        source: { name: '[EMF] Entity Model Features', role: 'candidate', versions: ['2.0.4'] },
        related: [], participants: [], requirement: '>=21',
      },
      {
        status: 'unknown', kind: 'other', reason: 'environment_version_unknown',
        source: { name: '[ETF] Entity Texture Features', role: 'dependency', versions: ['6.0.3'] },
        related: [], participants: [], requirement: '>=21',
      },
    ];
    // The disabled installed mod is a report-only potential finding; it must
    // not turn this batch into "possible conflict".
    const html = renderResult([finding('potential', { code: 'mod_disabled' })], false, false, unknownOnly);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('A compatibility problem is possible');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
    expect(html.match(/\[EMF\] Entity Model Features/g)).toHaveLength(1);
    expect(html.match(/\[ETF\] Entity Texture Features/g)).toHaveLength(1);
    expect(html).not.toContain('not-a-range');
    expect(html).not.toContain('>=21');
    expect(html).not.toContain('dependency_version_unverified');
  });

  it('shows a duplicate ID as a possible problem without an override checkbox', () => {
    const html = renderResult([], false, false, [
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: { name: 'VeinMiner', role: 'candidate', versions: ['2.0.0'] },
        related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
        participants: [], requirement: 'not-a-range',
      },
      {
        status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id',
        source: null, related: [], requirement: null,
        participants: [
          { name: 'VeinMiner', role: 'candidate', versions: ['2.0.0'] },
          { name: 'Async', role: 'installed', versions: ['0.1.0'] },
        ],
      },
    ]);

    expect(html).toContain('data-status="potential"');
    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('A potential problem was found. Some mods also could not be checked for compatibility.');
    expect(html).toContain('Several mods use the same internal identifier');
    expect(html).toContain('VeinMiner');
    expect(html).toContain('Async');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('explains a confirmed dependency mismatch and exposes the override', () => {
    const html = renderResult([], true, false, [{
      status: 'confirmed', kind: 'dependency', reason: 'dependency_version_mismatch',
      source: { name: 'Sodium Extra', role: 'candidate', versions: ['0.5.10'] },
      related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2+mc26.3'] }],
      participants: [], requirement: '>=1.0',
    }]);

    expect(html).toContain('data-status="confirmed"');
    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Update Sodium');
    expect(html).toContain('Sodium Extra requires Sodium version &gt;=1.0 or a compatible version, but 0.9.2+mc26.3 is installed.');
    expect(html).toContain('type="checkbox"');
    expect(html).not.toContain('planned:');
  });

  it('keeps a confirmed conflict and an unknown check visible side by side', () => {
    const html = renderResult([], false, false, [{
      status: 'confirmed', kind: 'dependency', reason: 'dependency_version_mismatch',
      source: { name: 'Sodium Extra', role: 'candidate', versions: ['0.5.10'] },
      related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
      participants: [], requirement: '>=1.0',
    }, {
      status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
      source: { name: '[EMF] Entity Model Features', role: 'candidate', versions: ['2.0.4'] },
      related: [{ name: 'Sodium', role: 'installed', versions: ['0.9.2'] }],
      participants: [], requirement: 'not-a-range',
    }]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('type="checkbox"');
    expect(html).toContain('Could not verify');
    expect(html).toContain('[EMF] Entity Model Features');
    // Both cards stay in the visible primary area, before the collapsed details.
    const details = html.indexOf('<details class="content-compatibility-review__details"');
    expect(html.indexOf('Update Sodium')).toBeLessThan(details === -1 ? html.length : details);
    expect(html.indexOf('[EMF] Entity Model Features'))
      .toBeLessThan(details === -1 ? html.length : details);
  });
});
