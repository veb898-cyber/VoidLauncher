import { describe, expect, it } from 'vitest';
import {
  advisoryAffectedVersionsKey,
  advisoryDescriptionKey,
  advisoryUrls,
  freeTypeNoticeKind,
  latestFixedVersion,
  type FreeTypeReport,
} from './freeTypeSecurity';

function report(overrides: Partial<FreeTypeReport> = {}): FreeTypeReport {
  return {
    status: 'no_known_advisory',
    freetype_version: '2.15.0',
    lwjgl_version: '3.3.6',
    library_name: 'org.lwjgl:lwjgl-freetype:3.3.6',
    integrity: 'verified',
    integrity_detail: null,
    advisories: [],
    recommendation: 'none',
    mapping_source: 'lwjgl-release-notes',
    source_url: null,
    reason: null,
    ...overrides,
  };
}

const advisory = {
  id: 'CVE-2025-27363',
  affected_versions: '2.13.0 and earlier',
  fixed_version: '2.13.1',
  url: 'https://nvd.nist.gov/vuln/detail/CVE-2025-27363',
};

describe('FreeType user-facing notice policy', () => {
  it('shows a compact warning only for a confirmed vulnerable version', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'vulnerable',
        advisories: [advisory],
      })),
    ).toBe('vulnerability');
  });

  it('hides an unlisted version instead of calling it unsafe', () => {
    expect(freeTypeNoticeKind(report())).toBeNull();
  });

  it('hides unknown and not-used checks', () => {
    expect(freeTypeNoticeKind(report({ status: 'unknown' }))).toBeNull();
    expect(freeTypeNoticeKind(report({ status: 'not_used' }))).toBeNull();
  });

  it('does not show a "safe" notice for a known unaffected version', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        freetype_version: '2.15.0',
        integrity: 'verified',
      })),
    ).toBeNull();
  });

  it('still surfaces a real local integrity mismatch', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        integrity: 'mismatch',
      })),
    ).toBe('integrity');
  });

  it('does not surface an unreadable local hash as a vulnerability warning', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        integrity: 'error',
      })),
    ).toBeNull();
  });
});

describe('FreeType advisory details', () => {
  it('maps CVEs to localized descriptions', () => {
    expect(advisoryDescriptionKey('CVE-2025-27363')).toBe(
      'instance_security.cve_2025_27363',
    );
  });

  it('maps built-in advisories to localized affected-version text', () => {
    expect(advisoryAffectedVersionsKey('CVE-2025-27363')).toBe(
      'instance_security.freetype_affected_cve_2025_27363',
    );
    expect(advisoryAffectedVersionsKey('CVE-2026-23865')).toBe(
      'instance_security.freetype_affected_cve_2026_23865',
    );
  });

  it('falls back to the backend range for an advisory this UI does not know', () => {
    expect(advisoryAffectedVersionsKey('CVE-2099-0001')).toBeNull();
  });

  it('uses numeric ordering when several fixes are present', () => {
    expect(
      latestFixedVersion(report({
        advisories: [
          { ...advisory, fixed_version: '2.14.2' },
          { ...advisory, id: 'CVE-2026-23865', fixed_version: '2.13.1' },
        ],
      })),
    ).toBe('2.14.2');
  });

  it('deduplicates official advisory URLs', () => {
    expect(
      advisoryUrls(report({
        advisories: [advisory, { ...advisory }],
        source_url: advisory.url,
      })),
    ).toEqual([advisory.url]);
  });
});
