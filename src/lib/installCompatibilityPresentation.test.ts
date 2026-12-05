import { describe, expect, it } from 'vitest';
import type { PreInstallFinding, PreInstallMod } from './installCompatibilityContract';
import {
  getPresentationStatus,
  groupModNames,
  groupPreInstallFindings,
  usefulUnknownFindings,
} from './installCompatibilityPresentation';

const candidate = (name: string): PreInstallMod => ({ name, role: 'candidate', versions: ['1.0'] });
const dependency = (name: string): PreInstallMod => ({ name, role: 'dependency', versions: ['1.0'] });
const installed = (name: string): PreInstallMod => ({ name, role: 'installed', versions: ['2.0'] });

function unknown(source: PreInstallMod, reason: string, overrides: Partial<PreInstallFinding> = {}): PreInstallFinding {
  return {
    status: 'unknown', kind: 'metadata', reason, source, related: [], participants: [],
    identifiers: [], requirement: null, ...overrides,
  };
}

function duplicate(participants: PreInstallMod[], identifiers: string[], status: PreInstallFinding['status'] = 'confirmed'): PreInstallFinding {
  return {
    status, kind: 'duplicate', reason: 'duplicate_mod_id', source: null, related: [],
    participants, identifiers, requirement: null,
  };
}

describe('groupPreInstallFindings', () => {
  it('merges repeated unknown causes for one mod into one entry', () => {
    const emf = candidate('[EMF] Entity Model Features');
    const etf = dependency('[ETF] Entity Texture Features');
    const grouped = groupPreInstallFindings([
      unknown(emf, 'metadata_incomplete'),
      unknown(emf, 'metadata_incomplete'),
      unknown(etf, 'metadata_incomplete'),
      unknown(emf, 'environment_version_unknown'),
    ]);

    expect(grouped).toHaveLength(2);
    expect(grouped[0].source?.name).toBe(emf.name);
    expect(grouped[0].reasons).toEqual(['metadata_incomplete', 'environment_version_unknown']);
    expect(grouped[0].findings).toHaveLength(3);
    expect(grouped[1].source?.name).toBe(etf.name);
  });

  it('groups duplicate-ID entries by the real shared identifier, not by their title', () => {
    const veinminer = candidate('VeinMiner');
    const plasmo = installed('Plasmo Voice');
    const async = installed('Async');
    const grouped = groupPreInstallFindings([
      duplicate([veinminer, plasmo, async], ['shared_id']),
      duplicate([async, veinminer, plasmo], ['shared_id']),
      duplicate([veinminer, plasmo], ['shared_id']),
    ]);

    expect(grouped).toHaveLength(1);
    expect(grouped[0].participants.map((participant) => participant.name).sort()).toEqual([
      'Async', 'Plasmo Voice', 'VeinMiner',
    ]);
    expect(grouped[0].participants.filter((participant) => participant.name === 'VeinMiner')).toHaveLength(1);
    expect(grouped[0].participants.find((participant) => participant.name === 'VeinMiner')?.role).toBe('candidate');
    expect(grouped[0].participants.filter((participant) => participant.role === 'installed')).toHaveLength(2);
    expect(grouped[0].presentationStatus).toBe('potential');
  });

  it('does not merge different duplicate identifiers that happen to share participants', () => {
    const shared = candidate('Shared Mod');
    const grouped = groupPreInstallFindings([
      duplicate([shared, installed('Mod A')], ['id_a']),
      duplicate([shared, installed('Mod B')], ['id_b']),
    ]);

    expect(grouped).toHaveLength(2);
    expect(grouped.map((group) => group.identifiers)).toEqual([['id_a'], ['id_b']]);
    expect(grouped.every((group) => group.presentationStatus === 'potential')).toBe(true);
  });

  it('falls back to the exact participant set when older payloads have no identifier', () => {
    const a = candidate('Mod A');
    const b = installed('Mod B');
    const grouped = groupPreInstallFindings([
      duplicate([a, b], []),
      duplicate([b, a], []),
      duplicate([a], []),
    ]);

    expect(grouped).toHaveLength(2);
    expect(grouped[0].participants).toHaveLength(2);
    expect(grouped[1].participants).toHaveLength(1);
  });

  it('keeps different dependency targets separate and merges repeated causes for one relation', () => {
    const source = candidate('Mod A');
    const finding = (target: PreInstallMod, reason: string, requirement = '>= 3'): PreInstallFinding => ({
      status: 'confirmed', kind: 'dependency', reason, source, related: [target], participants: [],
      identifiers: [], requirement,
    });

    const grouped = groupPreInstallFindings([
      finding(installed('Library B'), 'dependency_version_mismatch', '>= 3'),
      finding(installed('Library B'), 'dependency_version_unknown', '>= 3'),
      finding(installed('Library C'), 'dependency_version_mismatch', '>= 4'),
    ]);

    expect(grouped).toHaveLength(2);
    const libraryB = grouped.find((group) => group.related[0]?.name === 'Library B');
    expect(libraryB?.reasons).toEqual(['dependency_version_mismatch', 'dependency_version_unknown']);
    expect(libraryB?.requirements).toEqual(['>= 3']);
    expect(grouped.find((group) => group.related[0]?.name === 'Library C')).toBeTruthy();
  });

  it('groups potential warnings about the same target across several sources', () => {
    const target = installed('Mod Menu');
    const finding = (name: string, requirement: string): PreInstallFinding => ({
      status: 'potential', kind: 'dependency', reason: 'dependency_version_unverified',
      source: candidate(name), related: [target], participants: [],
      identifiers: [], requirement,
    });

    const grouped = groupPreInstallFindings([
      finding('Mod A', '>= 10'),
      finding('Mod B', '>= 10'),
      finding('Mod C', '>= 11'),
    ]);

    expect(grouped).toHaveLength(1);
    expect(grouped[0].sources.map((source) => source.name)).toEqual(['Mod A', 'Mod B', 'Mod C']);
    expect(grouped[0].requirements).toEqual(['>= 10', '>= 11']);
  });

  it('keeps confirmed dependency relations source-specific', () => {
    const target = installed('Mod Menu');
    const finding = (name: string): PreInstallFinding => ({
      status: 'confirmed', kind: 'dependency', reason: 'dependency_version_mismatch',
      source: candidate(name), related: [target], participants: [],
      identifiers: [], requirement: '>= 10',
    });

    expect(groupPreInstallFindings([finding('Mod A'), finding('Mod B')])).toHaveLength(2);
  });

  it('keeps different incompatibility targets separate', () => {
    const source = candidate('Mod A');
    const finding = (target: PreInstallMod): PreInstallFinding => ({
      status: 'confirmed', kind: 'incompatibility', reason: 'declared_incompatibility',
      source, related: [target], participants: [], identifiers: [], requirement: null,
    });

    expect(groupPreInstallFindings([
      finding(candidate('Mod B')),
      finding(installed('Mod C')),
    ])).toHaveLength(2);
  });

  it('does not promote unknown or duplicate risks into confirmed incompatibilities', () => {
    expect(getPresentationStatus(unknown(candidate('Mod A'), 'metadata_incomplete'))).toBe('unknown');
    expect(getPresentationStatus(duplicate([candidate('Mod A'), installed('Mod B')], ['id']))).toBe('potential');
  });
});

describe('usefulUnknownFindings', () => {
  it('hides candidate-only metadata noise but keeps cross-mod checks', () => {
    const updated = candidate('Sodium');
    const library = dependency('Fabric API');
    const grouped = groupPreInstallFindings([
      unknown(updated, 'metadata_incomplete'),
      unknown(updated, 'environment_version_unknown'),
      unknown(library, 'metadata_incomplete'),
      unknown(updated, 'dependency_version_unverified', {
        kind: 'dependency', related: [installed('Sodium')], requirement: '>= 2',
      }),
    ]);

    const useful = usefulUnknownFindings(grouped);
    expect(useful).toHaveLength(2);
    expect(useful.map((group) => group.source?.name)).toEqual(['Fabric API', 'Sodium']);
    expect(useful.some((group) => group.reason === 'environment_version_unknown')).toBe(false);
  });
});

describe('groupModNames', () => {
  it('lists every readable participant once', () => {
    const group = groupPreInstallFindings([
      duplicate([
        candidate('VeinMiner'),
        installed('Async'),
        installed('Async'),
      ], ['id']),
    ])[0];
    expect(groupModNames(group)).toEqual(['VeinMiner', 'Async']);
  });
});
