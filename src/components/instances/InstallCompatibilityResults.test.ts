import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
// @ts-expect-error Node types are not part of the frontend TypeScript setup.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { en } from '../../lib/i18n/en';
import { ru } from '../../lib/i18n/ru';
import type { PreInstallFinding, PreInstallMod } from '../../lib/installCompatibilityContract';
import { InstallCompatibilityResults } from './InstallCompatibilityResults';

function mod(
  name: string,
  role: PreInstallMod['role'] = 'candidate',
  versions: string[] = ['1.0'],
): PreInstallMod {
  return { name, role, versions };
}

function pre(overrides: Partial<PreInstallFinding> = {}): PreInstallFinding {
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
  status: PreInstallFinding['status'] = 'confirmed',
): PreInstallFinding {
  return {
    status,
    kind: 'duplicate',
    reason: 'duplicate_mod_id',
    source: null,
    related: [],
    participants,
    identifiers,
    requirement: null,
  };
}

function affectedModsBlock(html: string): string {
  const start = html.indexOf('<div class="content-compatibility-review__duplicates-mods">');
  if (start === -1) return '';
  const end = html.indexOf('<details class="content-compatibility-review__duplicates-technical"', start);
  return html.slice(start, end === -1 ? undefined : end);
}

function technicalDetailsBlock(html: string): string {
  const start = html.indexOf('<details class="content-compatibility-review__duplicates-technical"');
  if (start === -1) return '';
  const end = html.indexOf('</details>', start);
  return html.slice(start, end === -1 ? undefined : end + '</details>'.length);
}

function renderResult(
  preInstallFindings: PreInstallFinding[] = [],
  preInstallComplete = true,
  includeMetadataWarning = false,
): string {
  useLanguageStore.setState({ language: 'en' });
  return renderToStaticMarkup(createElement(InstallCompatibilityResults, {
    preInstallComplete,
    preInstallFindings,
    candidateMetadataWarnings: includeMetadataWarning
      ? [{ candidateName: 'Example Mod', candidateVersion: '1.0', issue: 'downloadOrChecksumFailed' }]
      : [],
    allowConfirmedConflicts: false,
    onAllowConfirmedConflictsChange: () => {},
  }));
}

describe('InstallCompatibilityResults', () => {
  it('has Russian translations for every compact review label', () => {
    const keys = [
      'content.install_compat_status_confirmed',
      'content.install_compat_status_potential',
      'content.install_compat_status_incomplete',
      'content.install_compat_status_clear',
      'content.install_compat_group_confirmed',
      'content.install_compat_group_potential',
      'content.install_compat_group_dependency_info',
      'content.install_compat_title_duplicate',
      'content.install_compat_title_missing_unknown',
      'content.install_compat_title_dependency',
      'content.install_compat_title_dependency_potential',
      'content.install_compat_title_loader',
      'content.install_compat_title_loader_potential',
      'content.install_compat_title_update',
      'content.install_compat_title_incompatibility',
      'content.install_compat_title_incompatibility_multiple',
      'content.install_compat_title_incompatibility_potential_multiple',
      'content.install_compat_title_incompatibility_target',
      'content.install_compat_title_incompatibility_potential_target',
      'content.install_compat_title_dependency_potential_target',
      'content.install_compat_duplicate_aggregate_title',
      'content.install_compat_duplicate_aggregate_short',
      'content.install_compat_duplicate_affected_mods',
      'content.install_compat_duplicate_technical_details',
      'content.install_compat_duplicate_group_title',
      'content.install_compat_incompatibility_short_targets',
      'content.install_compat_title_potential',
      'content.install_compat_duplicate_short',
      'content.install_compat_duplicate_explanation',
      'content.install_compat_dependency_short',
      'content.install_compat_dependency_selected_short',
      'content.install_compat_dependency_potential_short',
      'content.install_compat_dependency_mismatch',
      'content.install_compat_incompatibility_short',
      'content.install_compat_incompatibility_potential_short',
      'content.install_compat_incompatibility_selected',
      'content.install_compat_incompatibility_installed',
      'content.install_compat_incompatibility_installed_source',
      'content.install_compat_incompatibility_mixed',
      'content.install_compat_incompatibility_potential',
      'content.install_compat_missing_dependency_short',
      'content.install_compat_missing_dependency_potential_short',
      'content.install_compat_missing_dependency_unknown',
      'content.install_compat_missing_dependency_unknown_potential',
      'content.install_compat_loader_short',
      'content.install_compat_loader_potential_short',
      'content.install_compat_unknown_heading',
      'content.install_compat_unknown_short_reason',
      'content.install_compat_unknown_reason_dependency',
      'content.install_compat_unknown_reason_environment',
      'content.install_compat_unknown_reason_loader',
      'content.install_compat_unknown_reason_metadata',
      'content.install_compat_unknown_reason_incompatibility',
      'content.install_compat_unknown_reason_default',
      'content.install_compat_override',
      'content.install_compat_override_warning',
      'content.install_compat_role_candidate',
      'content.install_compat_role_dependency',
      'content.install_compat_role_installed',
      'content.install_compat_unverified_candidates',
      'content.install_compat_action_update',
      'content.install_compat_action_selected',
    ] as const;

    for (const key of keys) {
      expect(ru[key]).toBeTruthy();
      expect(ru[key]).not.toBe(en[key]);
    }
  });

  it('merges repeated potential warnings about the same dependency target', () => {
    const html = renderResult([
      pre({
        status: 'potential',
        reason: 'dependency_version_unverified',
        source: mod('Mod A'),
        related: [mod('Mod Menu', 'installed', ['11.0.5'])],
        requirement: '>= 10',
      }),
      pre({
        status: 'potential',
        reason: 'dependency_version_unverified',
        source: mod('Mod B'),
        related: [mod('Mod Menu', 'installed', ['11.0.5'])],
        requirement: '>= 10',
      }),
    ]);

    expect(html.match(/data-kind="dependency"/g)).toHaveLength(1);
    expect(html.match(/Compatibility with Mod Menu needs checking/g)).toHaveLength(1);
    expect(html).toContain('Mod A needs Mod Menu');
    expect(html).toContain('Mod B needs Mod Menu');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('keeps a confirmed dependency on one compact row and keeps the override', () => {
    const html = renderResult([pre()]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Update Installed Library');
    expect(html).toContain('Installed Library: required &gt;= 2.0, found 2.0.');
    expect(html.match(/Example Mod requires Installed Library/g)).toHaveLength(1);
    expect(html.match(/Update Installed Library or choose a different version of Example Mod\./g)).toHaveLength(1);
    expect(html).toContain('type="checkbox"');
    expect(html).toContain('Continue installation despite this warning');

    // One collapsed row; the full explanation lives in its details.
    expect(html.match(/data-kind="dependency"/g)).toHaveLength(1);
    expect(html).toContain('<details class="content-compatibility-review__issue content-compatibility-review__issue--confirmed"');
    expect(html).not.toContain('content-compatibility-review__issue--confirmed" open');
    expect(html).not.toContain('example_internal_id');
    expect(html).not.toContain('dependency_requirement_mismatch');
    expect(html).not.toContain('sensitive-snapshot-hash');
  });

  it('does not drag unrelated participants into a dependency row', () => {
    const html = renderResult([pre({
      participants: [mod('Example Mod'), mod('Installed Library', 'installed', ['2.0']), mod('Voxy', 'installed', ['0.2.20'])],
    })]);

    expect(html).toContain('Example Mod · Installed Library');
    expect(html).not.toContain('Voxy');
  });

  it('does not present a potential dependency as a confirmed mismatch', () => {
    const html = renderResult([pre({
      status: 'potential',
      reason: 'dependency_version_unverified',
    })]);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
    expect(html).toContain('Could not confirm that Installed Library version 2.0 fits.');
    expect(html).toContain('We could not confirm whether the installed version (2.0) will work.');
    expect(html).not.toContain('but 2.0 is installed');
    expect(html).not.toContain('Update Installed Library');
  });

  it('keeps a clean result empty apart from the status', () => {
    const html = renderResult();
    expect(html).toContain('No known compatibility problems found');
    expect(html).not.toContain('content-compatibility-review__issue');
    expect(html).not.toContain('content-compatibility-review__unknown');
    expect(html).not.toContain('type="checkbox"');
  });

  it('aggregates repeated duplicate-ID findings into one compact entry', () => {
    const veinminer = mod('VeinMiner');
    const plasmo = mod('Plasmo Voice', 'installed', ['2.0']);
    const async = mod('Async', 'installed', ['1.0']);
    const html = renderResult([
      duplicate([veinminer, plasmo, async], ['shared_id']),
      duplicate([async, veinminer, plasmo], ['shared_id']),
      duplicate([veinminer, plasmo], ['shared_id']),
    ]);
    const affected = affectedModsBlock(html);
    const technical = technicalDetailsBlock(html);

    expect(html.match(/data-kind="duplicate-aggregate"/g)).toHaveLength(1);
    expect(html.match(/Internal identifier matches \(1\)/g)).toHaveLength(1);
    expect(html).toContain('VeinMiner · Plasmo Voice · Async');
    expect(html.match(/Several mods use the same internal identifiers\. Launch conflicts are possible\./g)).toHaveLength(1);
    expect(html).toContain('Affected mods (3)');
    expect(affected.match(/VeinMiner/g)).toHaveLength(1);
    expect(affected.match(/Plasmo Voice/g)).toHaveLength(1);
    expect(affected.match(/Async/g)).toHaveLength(1);
    expect(html).toContain('Technical details — 1 groups');
    expect(technical).toContain('Group 1 · 3 mods');
    expect(technical).toContain('VeinMiner (1.0) — selected');
    expect(technical).toContain('Plasmo Voice (2.0) — installed');
    expect(html).not.toContain('duplicate_mod_id');
    expect(html).not.toContain('shared_id');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('keeps different duplicate identifiers as separate groups inside technical details', () => {
    const html = renderResult([
      duplicate([mod('Mod A'), mod('Installed One', 'installed')], ['id_one']),
      duplicate([mod('Mod B'), mod('Installed Two', 'installed')], ['id_two']),
    ]);
    const affected = affectedModsBlock(html);
    const technical = technicalDetailsBlock(html);

    expect(html.match(/data-kind="duplicate-aggregate"/g)).toHaveLength(1);
    expect(html.match(/data-kind="duplicate"/g)).toBeNull();
    expect(html.match(/Internal identifier matches \(2\)/g)).toHaveLength(1);
    expect(html).toContain('Affected mods (4)');
    expect(affected).toContain('Mod A');
    expect(affected).toContain('Installed One');
    expect(affected).toContain('Mod B');
    expect(affected).toContain('Installed Two');
    expect(html).toContain('Technical details — 2 groups');
    expect(technical).toContain('Group 1 · 2 mods');
    expect(technical).toContain('Group 2 · 2 mods');
    expect(html).not.toContain('id_one');
    expect(html).not.toContain('id_two');
  });

  it('renders ten duplicate groups as one summary with all groups in technical details', () => {
    const groups = Array.from({ length: 10 }, (_, index) => duplicate([
      mod(`Mod ${index}`),
      mod(`Installed ${index}`, 'installed'),
    ], [`internal_${index}`]));
    const html = renderResult(groups);
    const affected = affectedModsBlock(html);
    const technical = technicalDetailsBlock(html);

    expect(html.match(/data-kind="duplicate-aggregate"/g)).toHaveLength(1);
    expect(html.match(/Internal identifier matches \(10\)/g)).toHaveLength(1);
    expect(html).toContain('Affected mods (20)');
    expect(html).toContain('Technical details — 10 groups');
    expect(technical.match(/Group \d+ · 2 mods/g)).toHaveLength(10);
    expect(html.match(/Several mods use the same internal identifiers\. Launch conflicts are possible\./g)).toHaveLength(1);
    for (let index = 0; index < 10; index += 1) {
      expect(affected).toContain(`Mod ${index}`);
      expect(affected).toContain(`Installed ${index}`);
      expect(technical).toContain(`Mod ${index}`);
      expect(technical).toContain(`Installed ${index}`);
      expect(html).not.toContain(`internal_${index}`);
    }
    expect(html).toContain('+17');
  });

  it('does not count repeated copies of the same duplicate group twice', () => {
    const shared = [mod('Mod A'), mod('Mod B', 'installed')];
    const html = renderResult([
      duplicate(shared, ['same_id']),
      duplicate([...shared].reverse(), ['same_id']),
      duplicate(shared, ['same_id']),
      duplicate([mod('Mod C'), mod('Mod D', 'installed')], ['other_id']),
    ]);
    const technical = technicalDetailsBlock(html);

    expect(html.match(/Internal identifier matches \(2\)/g)).toHaveLength(1);
    expect(html).toContain('Technical details — 2 groups');
    expect(technical.match(/Group \d+ · 2 mods/g)).toHaveLength(2);
    expect(html).not.toContain('same_id');
    expect(html).not.toContain('other_id');
  });

  it('lists every participant once in the aggregate summary', () => {
    const html = renderResult([
      duplicate([mod('Fabric API'), mod('Sodium')], ['id_one']),
      duplicate([mod('Fabric API'), mod('Mod Menu')], ['id_two']),
    ]);
    const summary = html.match(/content-compatibility-review__duplicates-summary">([\s\S]*?)<\/summary>/)?.[1] ?? '';

    expect(summary.match(/Fabric API/g)).toHaveLength(1);
    expect(summary).toContain('Fabric API · Sodium · Mod Menu');
  });

  it('lists six affected mods once even when they repeat across six groups', () => {
    const names = ['Mod Menu', 'Fabric API', 'Sodium', 'Iris Shaders', 'ViaFabricPlus', 'Text Placeholder API'];
    const groups = [
      [0, 1, 2], [0, 1], [0, 1, 3], [0, 1], [0, 1, 4], [0, 1, 5],
    ].map((indexes, groupIndex) => duplicate(
      indexes.map((index) => mod(names[index], index === 0 ? 'candidate' : 'installed')),
      [`internal_${groupIndex}`],
    ));
    const html = renderResult(groups);
    const affected = affectedModsBlock(html);
    const technical = technicalDetailsBlock(html);

    expect(html.match(/Internal identifier matches \(6\)/g)).toHaveLength(1);
    expect(html).toContain('Affected mods (6)');
    for (const name of names) {
      expect(affected.match(new RegExp(name, 'g'))).toHaveLength(1);
    }
    expect(html).toContain('Technical details — 6 groups');
    expect(technical.match(/Group \d+ · \d+ mods/g)).toHaveLength(6);
    for (const name of names) expect(technical).toContain(name);
    expect(technical).toContain('selected');
    expect(technical).toContain('installed');
    expect(html.match(/Several mods use the same internal identifiers\. Launch conflicts are possible\./g)).toHaveLength(1);
    for (let index = 0; index < 6; index += 1) expect(html).not.toContain(`internal_${index}`);
  });

  it('merges roles and versions for a mod reused in several groups', () => {
    const html = renderResult([
      duplicate([mod('Mod Menu', 'candidate', ['11.0.5']), mod('Fabric API')], ['first']),
      duplicate([mod('Mod Menu', 'installed', ['11.0.4']), mod('Fabric API')], ['second']),
    ]);
    const affected = affectedModsBlock(html);

    expect(affected).toContain('Mod Menu (11.0.5, 11.0.4) — selected, installed');
    expect(affected.match(/Mod Menu/g)).toHaveLength(1);
  });

  it('keeps the aggregate and technical details closed by default and groups nested', () => {
    const html = renderResult([
      duplicate([mod('Mod A'), mod('Mod B')], ['id_one']),
      duplicate([mod('Mod C'), mod('Mod D')], ['id_two']),
    ]);
    const outerStart = html.indexOf('<details class="content-compatibility-review__duplicates"');
    const outerTag = html.slice(outerStart, html.indexOf('>', outerStart) + 1);
    const technicalStart = html.indexOf('<details class="content-compatibility-review__duplicates-technical"');
    const technicalTag = html.slice(technicalStart, html.indexOf('>', technicalStart) + 1);
    const affected = affectedModsBlock(html);
    const technical = technicalDetailsBlock(html);

    expect(outerTag).not.toContain(' open');
    expect(technicalTag).not.toContain(' open');
    expect(affected).not.toContain('Group 1');
    expect(technical).toContain('Group 1 · 2 mods');
    expect(technical).toContain('Group 2 · 2 mods');
  });

  it('hides the headline name preview when the duplicate aggregate is open', () => {
    const css = readFileSync(new URL('../../index.css', import.meta.url), 'utf8');
    expect(css).toContain(
      '.content-compatibility-review__duplicates[open] .content-compatibility-review__duplicates-summary .content-compatibility-review__issue-mods',
    );
  });

  it('compacts a long participant list but keeps every name in details', () => {
    const html = renderResult([
      duplicate([
        mod('Mod A'), mod('Mod B'), mod('Mod C'), mod('Mod D'), mod('Installed One', 'installed'),
      ], ['shared']),
    ]);
    const affected = affectedModsBlock(html);

    expect(html).toContain('Mod A · Mod B · Mod C +2');
    expect(affected).toContain('Affected mods (5)');
    for (const name of ['Mod A', 'Mod B', 'Mod C', 'Mod D', 'Installed One']) {
      expect(affected.match(new RegExp(name, 'g'))).toHaveLength(1);
    }
    expect(html).toContain('Group 1 · 5 mods');
    expect(html).toContain('Mod D (1.0) — selected');
    expect(html).toContain('Installed One (1.0) — installed');
  });

  it('does not treat a duplicate identifier as a confirmed incompatibility', () => {
    const html = renderResult([duplicate([mod('Mod A'), mod('Mod B', 'installed')], ['id'])]);
    expect(html).toContain('data-status="potential"');
    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Internal identifier matches (1)');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('keeps explicit declared incompatibilities compact but fully explained', () => {
    const html = renderResult([pre({
      kind: 'incompatibility',
      reason: 'declared_incompatibility',
      source: mod('Mod A'),
      related: [mod('Mod B')],
      requirement: null,
    })]);

    expect(html).toContain('Incompatible with Mod B');
    expect(html).toContain('Mod A is marked as incompatible with Mod B.');
    expect(html).toContain('Both Mod A and Mod B are selected for installation and are marked as incompatible.');
    expect(html).toContain('type="checkbox"');
  });

  it('shows every incompatibility target in the title and short text', () => {
    const html = renderResult([pre({
      kind: 'incompatibility',
      reason: 'declared_incompatibility',
      source: mod('More Culling', 'installed'),
      related: [mod('Sodium', 'candidate'), mod('Voxy', 'installed')],
      participants: [mod('More Culling', 'installed'), mod('Sodium', 'candidate'), mod('Voxy', 'installed')],
      requirement: null,
    })]);

    expect(html).toContain('Incompatible with several mods');
    expect(html).toContain('More Culling is marked as incompatible with Sodium, Voxy.');
    expect(html).toContain('More Culling · Sodium · Voxy');
    expect(html).not.toContain('Incompatible with Sodium');
  });

  it('does not add unrelated participants to an incompatibility row', () => {
    const html = renderResult([pre({
      kind: 'incompatibility',
      reason: 'declared_incompatibility',
      source: mod('More Culling', 'installed'),
      related: [mod('Sodium', 'candidate')],
      participants: [mod('More Culling', 'installed'), mod('Sodium', 'candidate'), mod('Voxy', 'installed')],
      requirement: null,
    })]);

    expect(html).toContain('More Culling · Sodium');
    expect(html).not.toContain('Voxy');
  });

  it('describes a potential incompatibility as unconfirmed', () => {
    const html = renderResult([pre({
      status: 'potential',
      kind: 'incompatibility',
      reason: 'incompatibility_unverified',
      source: mod('Mod A'),
      related: [mod('Mod B')],
      requirement: null,
    })]);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('A conflict is possible, but not confirmed.');
    expect(html).toContain('may not work together, but this could not be confirmed');
    expect(html).not.toContain('marked as incompatible');
    expect(html).not.toContain('type="checkbox"');
  });

  it('shows a loader warning before the override and without raw declarations', () => {
    const html = renderResult([pre({
      status: 'potential',
      kind: 'loader',
      reason: 'loader_mismatch',
      source: mod('Selected Mod'),
      related: [],
      requirement: null,
    })]);

    expect(html).toContain('Loader compatibility needs checking');
    expect(html).toContain('Loader support could not be confirmed.');
    expect(html).not.toContain('declares');
    expect(html).not.toContain('Fabric');
  });

  it('presents an unidentified dependency neutrally and still requires the override', () => {
    const html = renderResult([pre({
      kind: 'missingDependency',
      reason: 'missing_dependency',
      source: mod('AsyncParticles'),
      related: [],
      requirement: null,
    })]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Dependency information');
    expect(html).toContain('Could not determine the required dependency');
    expect(html).toContain('AsyncParticles: the mod data does not identify the required dependency.');
    expect(html).toContain('The update stays paused until this can be resolved.');
    expect(html).not.toContain('A required mod is missing');
    expect(html).not.toContain('its name is missing');
    expect(html).not.toContain('Update ');
    expect(html).toContain('type="checkbox"');
    // It is not placed under the confirmed-conflict heading.
    expect(html).not.toContain('<h4>Confirmed conflicts</h4>');
  });

  it('does not turn a potential missing dependency into a confirmed conflict', () => {
    const html = renderResult([pre({
      status: 'potential',
      kind: 'missingDependency',
      reason: 'dependency_version_unverified',
      source: mod('AsyncParticles'),
      related: [],
      requirement: null,
    })]);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('AsyncParticles: could not confirm which dependency is required.');
    expect(html).not.toContain('A required mod is missing');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('hides a "could not verify" section when it only repeats the updated mod', () => {
    const html = renderResult([
      {
        status: 'unknown', kind: 'metadata', reason: 'metadata_incomplete',
        source: mod('Sodium'), related: [], participants: [], identifiers: [], requirement: null,
      },
      {
        status: 'unknown', kind: 'other', reason: 'environment_version_unknown',
        source: mod('Sodium'), related: [], participants: [], identifiers: [], requirement: '>=21',
      },
    ], false);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('Sodium');
    expect(html).not.toContain('content-compatibility-review__unknown');
    expect(html).not.toContain('>=21');
    expect(html).not.toContain('environment_version_unknown');
  });

  it('shows one compact unverified summary for real cross-mod checks', () => {
    const html = renderResult([
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
        related: [mod('Sodium', 'installed', ['0.9.2'])],
        participants: [], identifiers: [], requirement: 'some-range',
      },
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: mod('[ETF] Entity Texture Features', 'dependency', ['6.0.3']),
        related: [mod('Sodium', 'installed', ['0.9.2'])],
        participants: [], identifiers: [], requirement: 'some-range',
      },
    ], false);

    expect(html.match(/content-compatibility-review__unknown"/g)).toHaveLength(1);
    expect(html.match(/Could not verify compatibility with other mods/g)).toHaveLength(1);
    expect(html).toContain('Some checks could not be completed. This does not mean the mods are incompatible.');
    expect(html.match(/Sodium/g)).toHaveLength(1); // unique affected mods
    expect(html).toContain('Could not verify a dependency version requirement.');
    expect(html).not.toContain('some-range');
    expect(html).not.toContain('dependency_version_unverified');
  });

  it('shows candidate file verification warnings inside collapsed additional details', () => {
    const html = renderResult([], true, true);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).toContain('Files we could not verify (1)');
    expect(html).toContain('Example Mod (1.0)');
    expect(html).toContain('Could not download and verify this file.');
    expect(html).not.toContain('No known compatibility problems found');
  });

  it('shows a confirmed loader problem with the override before any details', () => {
    const html = renderResult([pre({
      kind: 'loader',
      reason: 'loader_dependency_mismatch',
      source: mod('Selected Mod'),
      related: [],
      requirement: null,
    })]);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Loader compatibility problem');
    expect(html).toContain('The mod may not support the instance loader.');
    expect(html).toContain('type="checkbox"');
    expect(html.indexOf('The mod may not support the instance loader.'))
      .toBeLessThan(html.indexOf('type="checkbox"'));
  });

  it('keeps confirmed, potential and unknown sections visually separate', () => {
    const html = renderResult([
      pre(),
      pre({
        status: 'potential',
        reason: 'dependency_version_unverified',
        source: mod('Mod A'),
        related: [mod('Mod B', 'installed')],
      }),
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: mod('Mod C'), related: [mod('Sodium', 'installed')],
        participants: [], identifiers: [], requirement: 'some-range',
      },
    ], false);

    expect(html.match(/<h4>Confirmed conflicts<\/h4>/g)).toHaveLength(1);
    expect(html.match(/<h4>Possible problems<\/h4>/g)).toHaveLength(1);
    expect(html.match(/Could not verify compatibility with other mods/g)).toHaveLength(1);
    expect(html).toContain('Incompatibility found');
    expect(html).toContain('Compatibility with Mod B needs checking');
    expect(html).toContain('type="checkbox"');
    expect(html).not.toContain('dependency_version_unverified');
  });

  it('does not let an installed-only potential finding turn unknown candidates into a conflict', () => {
    const html = renderResult([
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
        related: [mod('Sodium', 'installed', ['0.9.2'])],
        participants: [], identifiers: [], requirement: 'not-a-range',
      },
    ], false);

    expect(html).toContain('Could not fully check compatibility');
    expect(html).not.toContain('A compatibility problem is possible');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
    expect(html).toContain('Could not verify compatibility with other mods');
    expect(html).not.toContain('not-a-range');
  });

  it('keeps candidate-only unknown noise out of a duplicate-ID review', () => {
    const html = renderResult([
      duplicate([
        mod('Not Enough Animations', 'candidate', ['1.7.4']),
        mod('Another Installed Mod', 'installed', ['1.0']),
      ], ['shared']),
      {
        status: 'unknown', kind: 'metadata', reason: 'metadata_incomplete',
        source: mod('Not Enough Animations', 'candidate', ['1.7.4']),
        related: [], participants: [], identifiers: [], requirement: null,
      },
    ], false);

    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Internal identifier matches (1)');
    expect(html).not.toContain('content-compatibility-review__unknown');
    expect(html).not.toContain('Could not verify compatibility with other mods');
    expect(html.match(/Not Enough Animations/g)).toHaveLength(3); // summary + affected list + technical group
    expect(html).not.toContain('Incompatibility found');
  });

  it('ignores report-only findings when no candidate is involved', () => {
    const html = renderResult([], true);
    expect(html).toContain('No known compatibility problems found');
    expect(html).not.toContain('Incompatibility found');
    expect(html).not.toContain('type="checkbox"');
  });

  it('keeps independent dependency relations separate', () => {
    const html = renderResult([
      pre({
        source: mod('Mod A'),
        related: [mod('Mod B', 'installed', ['2'])],
        requirement: '>= 3',
      }),
      pre({
        source: mod('Mod C'),
        related: [mod('Mod D', 'candidate', ['2'])],
        requirement: '>= 4',
      }),
    ]);

    expect(html).toContain('Mod A requires Mod B');
    expect(html).toContain('Mod C needs Mod D');
    expect(html).toContain('Choose compatible versions of both mods.');
    expect(html).not.toContain('Mod A requires Mod D');
    expect(html).not.toContain('Mod C requires Mod B');
    expect(html.match(/data-kind="dependency"/g)).toHaveLength(2);
  });

  it('keeps confirmed and unknown checks side by side without promoting the unknown result', () => {
    const html = renderResult([
      pre(),
      {
        status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
        source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
        related: [mod('Sodium', 'installed', ['0.9.2'])],
        participants: [], identifiers: [], requirement: 'not-a-range',
      },
    ], false);

    expect(html).toContain('Incompatibility found');
    expect(html).toContain('type="checkbox"');
    expect(html).toContain('Could not verify compatibility with other mods');
    expect(html).toContain('[EMF] Entity Model Features');
    expect(html).not.toContain('dependency_version_unverified');
  });
});
