import { describe, expect, it } from 'vitest';
import type { PreInstallFinding, PreInstallMod } from './installCompatibilityContract';
import { getPresentationStatus, groupPreInstallFindings } from './installCompatibilityPresentation';

const candidate = (name: string): PreInstallMod => ({ name, role: 'candidate', versions: ['1.0'] });
const installed = (name: string): PreInstallMod => ({ name, role: 'installed', versions: ['2.0'] });

function unknown(source: PreInstallMod, reason: string): PreInstallFinding {
  return { status: 'unknown', kind: 'metadata', reason, source, related: [], participants: [], requirement: null };
}

describe('groupPreInstallFindings', () => {
  it('reduces four repeated EMF and ETF unknown findings to two mod cards while retaining distinct causes', () => {
    const emf = candidate('[EMF] Entity Model Features');
    const etf = candidate('[ETF] Entity Texture Features');
    const grouped = groupPreInstallFindings([
      unknown(emf, 'metadata_incomplete'),
      unknown(emf, 'metadata_incomplete'),
      unknown(etf, 'metadata_incomplete'),
      unknown(etf, 'metadata_incomplete'),
      unknown(emf, 'mod_identity_unknown'),
    ]);

    expect(grouped).toHaveLength(2);
    expect(grouped.map((item) => item.source?.name)).toEqual([emf.name, etf.name]);
    expect(grouped[0].unknownCauses.map((cause) => cause.reason)).toEqual([
      'metadata_incomplete', 'mod_identity_unknown',
    ]);
    expect(grouped[1].unknownCauses.map((cause) => cause.reason)).toEqual(['metadata_incomplete']);
  });

  it('groups duplicate internal-ID findings only when the participant set and status match', () => {
    const veinminer = candidate('VeinMiner');
    const plasmo = installed('Plasmo Voice');
    const async = installed('Async');
    const duplicate = (participants: PreInstallMod[]): PreInstallFinding => ({
      status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id',
      source: null, related: [], participants, requirement: null,
    });

    const grouped = groupPreInstallFindings([
      duplicate([veinminer, plasmo, async]),
      duplicate([async, veinminer, plasmo]),
      { ...duplicate([veinminer, plasmo]), status: 'potential' },
    ]);

    expect(grouped).toHaveLength(2);
    const confirmed = grouped.find((item) => item.status === 'confirmed');
    expect(confirmed?.participants.map((participant) => participant.name).sort()).toEqual([
      'Async', 'Plasmo Voice', 'VeinMiner',
    ]);
    expect(confirmed?.participants.filter((participant) => participant.name === 'VeinMiner')).toHaveLength(1);
    expect(confirmed?.participants.find((participant) => participant.name === 'VeinMiner')?.role).toBe('candidate');
    expect(confirmed?.participants.filter((participant) => participant.role === 'installed')).toHaveLength(2);
    expect(confirmed?.status).toBe('confirmed');
    expect(confirmed?.presentationStatus).toBe('potential');
  });

  it('does not promote unknown IDs into a confirmed incompatibility', () => {
    const duplicate: PreInstallFinding = {
      status: 'potential', kind: 'duplicate', reason: 'duplicate_mod_id',
      source: null, related: [], participants: [candidate('Mod A'), installed('Mod B')], requirement: null,
    };
    expect(getPresentationStatus(duplicate)).toBe('potential');
    expect(getPresentationStatus(unknown(candidate('Mod A'), 'metadata_incomplete'))).toBe('unknown');
  });

  it('keeps different unknown dependency relationships separate inside their mod grouping', () => {
    const mod = candidate('Mod A');
    const base = unknown(mod, 'dependency_version_unknown');
    const grouped = groupPreInstallFindings([
      { ...base, kind: 'dependency', related: [installed('Library B')], requirement: '>= 2' },
      { ...base, kind: 'dependency', related: [installed('Library C')], requirement: '>= 3' },
    ]);

    expect(grouped).toHaveLength(1);
    expect(grouped[0].unknownCauses).toHaveLength(2);
    expect(grouped[0].unknownCauses.map((cause) => cause.related[0].name)).toEqual(['Library B', 'Library C']);
  });

  it('does not merge dependencies just because they have the same source mod', () => {
    const source = candidate('Mod A');
    const finding = (target: PreInstallMod): PreInstallFinding => ({
      status: 'confirmed', kind: 'dependency', reason: 'dependency_version_mismatch',
      source, related: [target], participants: [], requirement: '>= 3',
    });

    expect(groupPreInstallFindings([finding(installed('Library B')), finding(installed('Library C'))])).toHaveLength(2);
  });
});
