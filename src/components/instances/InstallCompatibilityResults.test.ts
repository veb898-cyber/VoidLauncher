import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { en } from '../../lib/i18n/en';
import { ru } from '../../lib/i18n/ru';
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
  complete = true,
  includeMetadataWarning = false,
  preInstallFindings?: PreInstallFinding[],
): string {
  useLanguageStore.setState({ language: 'en' });
  const value: InstallCompatibility = {
    report: { complete, filesAnalyzed: 3, findings },
    snapshotFingerprint: 'sensitive-snapshot-hash',
    candidateMetadataWarnings: includeMetadataWarning
      ? [{ candidateName: 'Example Mod', candidateVersion: '1.0', issue: 'downloadOrChecksumFailed' }]
      : [],
    preInstallFindings: preInstallFindings ?? findings.map((item) => ({
      status: item.status,
      kind: item.code === 'loader_mismatch' ? 'loader' : 'dependency',
      source: { name: 'Example Mod', role: 'candidate', versions: ['1.2'] },
      related: [{ name: 'Installed Library', role: 'installed', versions: ['2.0'] }],
      participants: [],
      requirement: '>= 2.0',
    })),
  };
  return renderToStaticMarkup(createElement(InstallCompatibilityResults, {
    report: value.report,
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
      'content.install_compat_role_installed',
      'content.install_compat_dependency_mismatch',
      'content.install_compat_unknown_version',
      'content.install_compat_missing_dependency',
    ] as const;

    for (const key of keys) {
      expect(ru[key]).toBeTruthy();
      expect(ru[key]).not.toBe(en[key]);
    }
  });

  it('shows a concise confirmed-conflict status and keeps the explicit override', () => {
    const html = renderResult([finding('confirmed')]);

    expect(html).toContain('Conflicts detected');
    expect(html).toContain('Some selected mods conflict with mods already installed.');
    expect(html).toContain('Install despite conflicts');
    expect(html).toContain('type="checkbox"');
    expect(html).not.toContain('confirmed ·');
  });

  it('shows a potential-warning status without requiring an override', () => {
    const html = renderResult([finding('potential')]);

    expect(html).toContain('Compatibility issues are possible');
    expect(html).toContain('Potential conflicts were found, but could not be confirmed with certainty.');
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

  it('does not show a clean status for unknown findings or an incomplete report', () => {
    const unknown = renderResult([finding('unknown')]);
    const incomplete = renderResult([], false);
    const metadataUnavailable = renderResult([], true, true);

    expect(unknown).toContain('Compatibility could not be fully checked');
    expect(incomplete).toContain('Compatibility could not be fully checked');
    expect(metadataUnavailable).toContain('Compatibility could not be fully checked');
    expect(unknown).not.toContain('No conflicts found');
    expect(incomplete).not.toContain('No conflicts found');
  });

  it('shows a clean status only when the completed report has no findings', () => {
    const html = renderResult([]);

    expect(html).toContain('No known conflicts found');
    expect(html).toContain('The selected mods passed checks for known conflicts with installed mods.');
  });

  it('keeps details collapsed and shows readable candidate and installed versions', () => {
    const html = renderResult([
      finding('confirmed', { affectedFiles: ['Example Mod.jar'] }),
      finding('confirmed', { affectedFiles: ['Another Mod.jar'] }),
    ]);

    expect(html).toContain('<details class="content-compatibility-review__details">');
    expect(html).not.toContain('<details class="content-compatibility-review__details" open');
    expect(html).toContain('<summary>More details</summary>');
    expect(html).toContain('Example Mod requires Installed Library version &gt;= 2.0 or a compatible version, but 2.0 is installed.');
    expect(html.match(/Example Mod requires Installed Library/g)).toHaveLength(1);
    expect(html).not.toContain('Related to:');
    expect(html).not.toContain('Involved mods:');
    expect(html).not.toContain('example_internal_id');
    expect(html).not.toContain('dependency_requirement_mismatch');
    expect(html).not.toContain('sensitive-snapshot-hash');
    expect(html).not.toContain('mod dependency details contain an internal identifier');
  });

  it('excludes installed-only findings when no candidate-attributed details exist', () => {
    const html = renderResult([finding('confirmed')], true, false, []);
    expect(html).toContain('Conflicts detected');
    expect(html).not.toContain('Example Mod (1.2)');
    expect(html).not.toContain('More details');
  });

  it('keeps independent dependency relations separate and renders unknown without a guessed target', () => {
    const html = renderResult([
      finding('confirmed'),
      finding('confirmed'),
    ], true, false, [
      { status: 'confirmed', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: ['1'] }, related: [{ name: 'Mod B', role: 'installed', versions: ['2'] }], participants: [], requirement: '>= 3' },
      { status: 'confirmed', kind: 'dependency', source: { name: 'Mod C', role: 'candidate', versions: ['1'] }, related: [{ name: 'Mod D', role: 'candidate', versions: ['2'] }], participants: [], requirement: '>= 4' },
    ]);
    expect(html).toContain('Mod A requires Mod B');
    expect(html).toContain('Mod C requires Mod D');
    expect(html).not.toContain('Mod A requires Mod D');
    expect(html).not.toContain('Mod C requires Mod B');

    const unknown = renderResult([finding('unknown')], true, false, [
      { status: 'unknown', kind: 'dependency', source: { name: 'Mod A', role: 'candidate', versions: [] }, related: [], participants: [], requirement: null },
    ]);
    expect(unknown).toContain('A dependency requirement may not be satisfied.');
    expect(unknown).not.toContain('requires Installed Library');
  });

  it('describes a missing required dependency without inventing a provider pair', () => {
    const html = renderResult([finding('confirmed')], true, false, [
      { status: 'confirmed', kind: 'missingDependency', source: { name: 'Mod A', role: 'candidate', versions: ['1'] }, related: [], participants: [], requirement: '>= 2' },
    ]);
    expect(html).toContain('Mod A requires a dependency that is not installed and is not present in the resolved install plan.');
    expect(html).not.toContain('Installed Library');
    expect(html).not.toContain('internal');
  });

  it('shows candidate verification warnings only inside the collapsed details', () => {
    const html = renderResult([], true, true);

    expect(html).toContain('Example Mod');
    expect(html).toContain('More details');
    expect(html).not.toContain('No known conflicts found');
  });
});
