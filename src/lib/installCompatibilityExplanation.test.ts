import { describe, expect, it } from 'vitest';
import { t } from './i18n';
import { useLanguageStore } from '../stores/languageStore';
import { en } from './i18n/en';
import { ru } from './i18n/ru';
import type { CandidateMetadataWarning, PreInstallFinding, PreInstallMod } from './installCompatibilityContract';
import { groupPreInstallFindings } from './installCompatibilityPresentation';
import {
  buildCompatibilityExplanation,
  compatibilityFindingShort,
  compatibilityFindingTitle,
  unknownReasonKey,
  type CompatibilityExplanationTarget,
} from './installCompatibilityExplanation';

function mod(
  name: string,
  role: PreInstallMod['role'] = 'candidate',
  versions: string[] = ['1.0'],
): PreInstallMod {
  return { name, role, versions };
}

function finding(overrides: Partial<PreInstallFinding> = {}): PreInstallFinding {
  return {
    status: 'confirmed',
    kind: 'dependency',
    reason: 'dependency_version_mismatch',
    source: mod('Example Mod'),
    related: [mod('Installed Library', 'installed', ['2.0'])],
    participants: [],
    identifiers: [],
    requirement: '>= 2.0',
    ...overrides,
  };
}

function duplicate(
  participants: PreInstallMod[],
  identifiers: string[],
): PreInstallFinding {
  return {
    status: 'confirmed',
    kind: 'duplicate',
    reason: 'duplicate_mod_id',
    source: null,
    related: [],
    participants,
    identifiers,
    requirement: null,
  };
}

function target(findingValue: PreInstallFinding): CompatibilityExplanationTarget {
  return { type: 'finding', group: groupPreInstallFindings([findingValue])[0] };
}

function updateTarget(name: string, versions: string[]): CompatibilityExplanationTarget {
  return target(finding({
    kind: 'incompatibility',
    reason: 'declared_incompatibility',
    source: mod(name, 'candidate', versions),
    related: [mod('Installed Blocker', 'installed', ['1.0'])],
    requirement: null,
  }));
}

function explain(
  targetValue: CompatibilityExplanationTarget,
  mode: 'install' | 'update' = 'install',
  updates: { name: string; oldVersion: string; newVersion: string }[] = [],
) {
  return buildCompatibilityExplanation(targetValue, { mode, updates }, t);
}

function allText(explanation: ReturnType<typeof buildCompatibilityExplanation>): string {
  return [
    explanation.title,
    explanation.statusLabel,
    explanation.statusNote,
    ...explanation.found,
    ...explanation.mods.flatMap((mod) => [
      mod.name,
      ...mod.versions,
      ...mod.roles,
      mod.change ?? '',
    ]),
    ...explanation.why,
    ...explanation.actions,
  ].join('\n');
}

describe('compatibility explanation', () => {
  it('explains a confirmed incompatibility without overstating the consequences', () => {
    const explanation = explain(target(finding({
      kind: 'incompatibility',
      reason: 'declared_incompatibility',
      source: mod('Mod A'),
      related: [mod('Mod B')],
      requirement: null,
    })));

    expect(explanation.status).toBe('confirmed');
    expect(explanation.statusLabel).toBe('Problem confirmed');
    expect(explanation.statusNote).toContain('does not mean that files are damaged');
    expect(explanation.title).toContain('Incompatible with Mod B');
    expect(explanation.found[0]).toContain('Mod A');
    expect(explanation.found[0]).toContain('Mod B');
    expect(explanation.why[0]).toContain('declares the other as incompatible');
    expect(explanation.actions[0]).toContain('Remove one of the conflicting mods');
    expect(explanation.mods.map((item) => item.name)).toEqual(['Mod A', 'Mod B']);
  });

  it('keeps a potential problem explicitly unconfirmed', () => {
    const explanation = explain(target(finding({
      status: 'potential',
      reason: 'dependency_version_unverified',
      source: mod('Mod A'),
      related: [mod('Mod B', 'installed', ['2.0'])],
    })));

    expect(explanation.status).toBe('potential');
    expect(explanation.statusLabel).toBe('Not confirmed');
    expect(explanation.statusNote).toContain('may work together normally');
    expect(explanation.found.join(' ')).toContain('could not confirm');
    expect(explanation.why[0]).toContain('could not confirm');
    expect(explanation.actions[0]).toContain('Check the dependency requirement');
    expect(allText(explanation)).not.toContain('Incompatibility found');
  });

  it('explains an unknown result as an incomplete check, not a conflict', () => {
    const explanation = explain(target(finding({
      status: 'unknown',
      kind: 'dependency',
      reason: 'dependency_version_unverified',
      source: mod('Mod A'),
      related: [mod('Mod B', 'installed', ['2.0'])],
      requirement: 'not-a-range',
    })));

    expect(explanation.status).toBe('unknown');
    expect(explanation.statusLabel).toBe('Check not completed');
    expect(explanation.statusNote).toContain('not evidence that the mod is incompatible');
    expect(explanation.title).toBe('Could not check Mod A compatibility');
    expect(explanation.why[0]).toContain('could not verify');
    expect(explanation.actions[0]).toContain('Run the check again');
    expect(allText(explanation)).not.toContain('not-a-range');
    expect(allText(explanation)).not.toContain('dependency_version_unverified');
  });

  it('lists affected mods with versions and install roles', () => {
    const explanation = explain(target(finding({
      source: mod('Selected Mod', 'candidate', ['1.0']),
      related: [mod('Installed Library', 'installed', ['2.0'])],
    })));

    expect(explanation.mods).toEqual([
      {
        key: JSON.stringify(['candidate', 'Selected Mod']),
        name: 'Selected Mod',
        versions: ['1.0'],
        roles: ['selected for installation'],
        change: null,
      },
      {
        key: JSON.stringify(['installed', 'Installed Library']),
        name: 'Installed Library',
        versions: ['2.0'],
        roles: ['installed in the instance'],
        change: null,
      },
    ]);
    expect(explanation.found[0]).toContain('Selected Mod');
    expect(explanation.found[0]).toContain('Installed Library');
    expect(explanation.found[0]).toContain('2.0');
  });

  it('distinguishes the current and new version in an update review', () => {
    const explanation = explain(
      target(finding({
        kind: 'incompatibility',
        reason: 'declared_incompatibility',
        source: mod('Sodium', 'candidate', ['0.9.4']),
        related: [mod('Installed Blocker', 'installed', ['1.0'])],
        requirement: null,
      })),
      'update',
      [{ name: 'Sodium', oldVersion: '0.9.2', newVersion: '0.9.4' }],
    );

    expect(explanation.contextLabel).toBe('Update review');
    expect(explanation.mods[0]).toMatchObject({
      name: 'Sodium',
      versions: ['0.9.4'],
      roles: ['new version'],
      change: 'Currently installed: 0.9.2 → selected: 0.9.4',
    });
    expect(explanation.mods[1].roles).toEqual(['other installed mod']);
    expect(allText(explanation)).not.toContain('selected for installation');
  });

  it('matches the right update when different projects share a display name', () => {
    const explanation = explain(
      updateTarget('Sodium', ['0.9.4']),
      'update',
      [
        { name: 'Sodium', oldVersion: '0.9.1', newVersion: '0.9.4' },
        { name: 'Sodium', oldVersion: '0.8.0', newVersion: '0.9.5' },
      ],
    );

    expect(explanation.mods[0]).toMatchObject({
      name: 'Sodium',
      versions: ['0.9.4'],
      roles: ['new version'],
      change: 'Currently installed: 0.9.1 → selected: 0.9.4',
    });
  });

  it('hides the old/new pair when duplicate names and versions are ambiguous', () => {
    const explanation = explain(
      updateTarget('Sodium', ['0.9.4']),
      'update',
      [
        { name: 'Sodium', oldVersion: '0.9.1', newVersion: '0.9.4' },
        { name: 'Sodium', oldVersion: '0.8.0', newVersion: '0.9.4' },
      ],
    );

    expect(explanation.mods[0].change).toBeNull();
  });

  it('hides the old/new pair when the candidate version does not match the update', () => {
    const explanation = explain(
      updateTarget('Sodium', ['0.9.4']),
      'update',
      [{ name: 'Sodium', oldVersion: '0.9.1', newVersion: '0.9.5' }],
    );

    expect(explanation.mods[0].change).toBeNull();
  });

  it('hides the old/new pair when the candidate has no known version', () => {
    const explanation = explain(
      updateTarget('Sodium', []),
      'update',
      [{ name: 'Sodium', oldVersion: '0.9.1', newVersion: '0.9.4' }],
    );

    expect(explanation.mods[0].change).toBeNull();
  });

  it('explains a missing dependency with a practical action', () => {
    const explanation = explain(target(finding({
      kind: 'missingDependency',
      reason: 'missing_dependency',
      source: mod('AsyncParticles'),
      related: [],
      requirement: null,
    })));

    expect(explanation.title).toBe('Could not determine the required dependency');
    expect(explanation.found[0]).toContain('AsyncParticles declares a required dependency');
    expect(explanation.why.join(' ')).toContain('searched installed and selected mods');
    expect(explanation.actions[0]).toContain('Open the mod page');
    expect(explanation.mods.map((item) => item.name)).toEqual(['AsyncParticles']);
  });

  it('aggregates duplicate groups into one explanation with every affected mod', () => {
    const groups = groupPreInstallFindings([
      duplicate([mod('Mod A'), mod('Installed One', 'installed', ['2.0'])], ['shared_one']),
      duplicate([mod('Mod B'), mod('Installed Two', 'installed', ['3.0'])], ['shared_two']),
    ]);
    const explanation = explain({ type: 'duplicates', groups });

    expect(explanation.status).toBe('potential');
    expect(explanation.title).toBe('Internal identifier matches (2)');
    expect(explanation.found[0]).toContain('same internal identifier');
    expect(explanation.found[1]).toContain('combines 2 groups');
    expect(explanation.mods.map((item) => item.name)).toEqual([
      'Mod A',
      'Installed One',
      'Mod B',
      'Installed Two',
    ]);
    expect(explanation.actions[0]).toContain('Keep only one of these mods');
    expect(allText(explanation)).not.toContain('shared_one');
    expect(allText(explanation)).not.toContain('shared_two');
    expect(allText(explanation)).not.toContain('duplicate_mod_id');
  });

  it('treats a metadata warning as a file problem, not a mod conflict', () => {
    const warning: CandidateMetadataWarning = {
      candidateName: 'Example Mod',
      candidateVersion: '1.0',
      issue: 'downloadOrChecksumFailed',
    };
    const explanation = explain({ type: 'metadata', warning });

    expect(explanation.status).toBe('metadata');
    expect(explanation.statusLabel).toBe('File verification issue');
    expect(explanation.title).toBe('Could not verify Example Mod (1.0)');
    expect(explanation.found[0]).toBe('Could not download and verify this file.');
    expect(explanation.why[0]).toContain('could not confirm the file metadata');
    expect(explanation.actions[0]).toContain('Repeat the download');
    expect(explanation.statusNote).toContain('not a confirmed conflict between mods');
    expect(explanation.mods[0]).toMatchObject({
      name: 'Example Mod',
      versions: ['1.0'],
      roles: ['selected file'],
    });
  });

  it('explains a disabled dependency without calling it missing', () => {
    const explanation = explain(target(finding({
      status: 'potential',
      reason: 'dependency_disabled',
      source: mod('Mod A'),
      related: [mod('Required Mod', 'installed', ['1.0'])],
      requirement: null,
    })));

    expect(explanation.found[0]).toContain('only detected file of Required Mod is disabled');
    expect(explanation.why[0]).toContain('present on disk but disabled');
    expect(explanation.actions[0]).toContain('Enable Required Mod');
    expect(allText(explanation)).not.toContain('missing');
  });

  it('does not present a recommended dependency as blocking', () => {
    const explanation = explain(target(finding({
      status: 'potential',
      reason: 'recommended_dependency_missing',
      source: mod('Mod A'),
      related: [mod('Recommended Mod', 'installed', [])],
      requirement: null,
    })));

    expect(explanation.found[0]).toContain('recommends Recommended Mod');
    expect(explanation.why[0]).toContain('recommendation, not a required dependency');
    expect(explanation.actions[0]).toContain('does not block the mod by itself');
  });

  it('translates every explanation label into Russian', () => {
    const keys = [
      'content.install_compat_explain_issue',
      'content.install_compat_metadata_group_note',
      'content.install_compat_modal_context_install',
      'content.install_compat_modal_context_update',
      'content.install_compat_modal_status_confirmed',
      'content.install_compat_modal_status_potential',
      'content.install_compat_modal_status_unknown',
      'content.install_compat_modal_status_metadata',
      'content.install_compat_modal_note_confirmed',
      'content.install_compat_modal_note_potential',
      'content.install_compat_modal_note_unknown',
      'content.install_compat_modal_note_metadata',
      'content.install_compat_modal_found_title',
      'content.install_compat_modal_affected_title',
      'content.install_compat_modal_why_title',
      'content.install_compat_modal_actions_title',
      'content.install_compat_modal_no_mods',
      'content.install_compat_modal_unknown_version',
      'content.install_compat_modal_role_candidate_install',
      'content.install_compat_modal_role_candidate_update',
      'content.install_compat_modal_role_dependency',
      'content.install_compat_modal_role_installed_install',
      'content.install_compat_modal_role_installed_update',
      'content.install_compat_modal_role_selected_file',
      'content.install_compat_modal_update_change',
      'content.install_compat_modal_duplicate_found',
      'content.install_compat_modal_duplicate_groups',
      'content.install_compat_modal_duplicate_why',
      'content.install_compat_modal_duplicate_action',
      'content.install_compat_modal_incompatibility_found_potential',
      'content.install_compat_modal_incompatibility_found_installed',
      'content.install_compat_modal_incompatibility_found_installed_source',
      'content.install_compat_modal_incompatibility_found_selected',
      'content.install_compat_modal_incompatibility_found_mixed',
      'content.install_compat_modal_incompatibility_found_declared_conflict',
      'content.install_compat_modal_incompatibility_why_confirmed',
      'content.install_compat_modal_incompatibility_why_potential',
      'content.install_compat_modal_incompatibility_why_declared_conflict',
      'content.install_compat_modal_incompatibility_action_confirmed',
      'content.install_compat_modal_incompatibility_action_potential',
      'content.install_compat_modal_dependency_found_recommended',
      'content.install_compat_modal_dependency_found_disabled',
      'content.install_compat_modal_dependency_found_potential_selected',
      'content.install_compat_modal_dependency_found_potential_installed',
      'content.install_compat_modal_dependency_found_selected',
      'content.install_compat_modal_dependency_found_installed',
      'content.install_compat_modal_dependency_why_confirmed',
      'content.install_compat_modal_dependency_why_potential',
      'content.install_compat_modal_dependency_why_disabled',
      'content.install_compat_modal_dependency_why_recommended',
      'content.install_compat_modal_dependency_action_installed',
      'content.install_compat_modal_dependency_action_selected',
      'content.install_compat_modal_dependency_action_disabled',
      'content.install_compat_modal_dependency_action_recommended',
      'content.install_compat_modal_dependency_action_verify',
      'content.install_compat_modal_missing_found_confirmed',
      'content.install_compat_modal_missing_found_potential',
      'content.install_compat_modal_missing_found_unknown_name',
      'content.install_compat_modal_missing_why_confirmed',
      'content.install_compat_modal_missing_why_potential',
      'content.install_compat_modal_missing_action_unknown_name',
      'content.install_compat_modal_missing_action_potential',
      'content.install_compat_modal_loader_found_confirmed',
      'content.install_compat_modal_loader_found_potential',
      'content.install_compat_modal_loader_why',
      'content.install_compat_modal_loader_action',
      'content.install_compat_modal_mod_check_found',
      'content.install_compat_modal_unknown_found',
      'content.install_compat_modal_unknown_why',
      'content.install_compat_modal_unknown_action',
      'content.install_compat_modal_other_found',
      'content.install_compat_modal_other_action',
      'content.install_compat_modal_fallback_why',
      'content.install_compat_modal_metadata_title',
      'content.install_compat_modal_metadata_why',
      'content.install_compat_modal_metadata_action_invalidPlanMetadata',
      'content.install_compat_modal_metadata_action_providerLookupFailed',
      'content.install_compat_modal_metadata_action_candidateUnavailable',
      'content.install_compat_modal_metadata_action_invalidChecksum',
      'content.install_compat_modal_metadata_action_downloadOrChecksumFailed',
      'content.install_compat_modal_metadata_action_cacheUnavailable',
      'content.install_compat_modal_metadata_action_cachePublishFailed',
      'content.install_compat_unknown_reason_no_compatible_version',
      'content.install_compat_unknown_reason_unavailable',
    ] as const;

    for (const key of keys) {
      expect(ru[key]).toBeTruthy();
      expect(ru[key]).not.toBe(en[key]);
    }
  });

  it('renders Russian explanations but never analyzer reason codes or internal ids', () => {
    useLanguageStore.setState({ language: 'ru' });
    try {
      const explanation = explain(target(finding({
        status: 'unknown',
        kind: 'dependency',
        reason: 'dependency_version_unverified',
        source: mod('Мод A'),
        related: [mod('Мод B', 'installed', ['2.0'])],
        requirement: 'internal-range',
      })));
      expect(explanation.title).toBe('Не удалось проверить совместимость Мод A');
      expect(explanation.statusLabel).toBe('Проверка не завершена');
      expect(explanation.actions[0]).toContain('Запустите проверку ещё раз');
      expect(allText(explanation)).not.toContain('dependency_version_unverified');
      expect(allText(explanation)).not.toContain('internal-range');
    } finally {
      useLanguageStore.setState({ language: 'en' });
    }
  });

  it('maps unknown reason codes to specific user-facing explanations', () => {
    expect(unknownReasonKey('metadata_incomplete'))
      .toBe('content.install_compat_unknown_reason_metadata_incomplete');
    expect(unknownReasonKey('loader_compatibility_unknown'))
      .toBe('content.install_compat_unknown_reason_loader_compatibility_unknown');
    expect(unknownReasonKey('dependency_version_unverified'))
      .toBe('content.install_compat_unknown_reason_dependency_version_unverified');
    expect(unknownReasonKey('dependency_new_reason'))
      .toBe('content.install_compat_unknown_reason_dependency');
  });

  it('uses the same title and short text for the row and the dialog', () => {
    const group = groupPreInstallFindings([finding()])[0];
    expect(compatibilityFindingTitle(group, t)).toBe('Update Installed Library');
    expect(compatibilityFindingShort(group, t)).toBe('Installed Library: required >= 2.0, found 2.0.');
  });
});
