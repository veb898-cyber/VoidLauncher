import { describe, expect, it } from 'vitest';
import { parseInstallCompatibility, validateInstallCompatibility } from './installCompatibilityContract';

const validResponse = {
  report: {
    complete: false,
    filesAnalyzed: 2,
    findings: [{
      code: 'metadata_incomplete',
      status: 'unknown',
      source: 'jar-descriptor',
      basis: 'descriptor unavailable',
      explanation: 'Compatibility could not be fully checked.',
      affectedFiles: ['example.jar'],
      affectedModIds: [],
    }],
  },
  snapshotFingerprint: 'snapshot-hash',
  candidateMetadataWarnings: [{ candidateName: 'Example Mod', issue: 'downloadOrChecksumFailed' }],
  preInstallFindings: [],
  preInstallComplete: false,
};

describe('parseInstallCompatibility', () => {
  it('accepts the backend response shape and preserves unknown findings and warnings', () => {
    const parsed = parseInstallCompatibility(validResponse);

    expect(parsed.candidateMetadataWarnings).toMatchObject(validResponse.candidateMetadataWarnings);
    expect(parsed.report.findings[0]).toMatchObject({ status: 'unknown', code: 'metadata_incomplete' });
    expect(parsed.preInstallComplete).toBe(false);
  });

  it('accepts an empty findings and warning list', () => {
    const parsed = parseInstallCompatibility({
      ...validResponse,
      report: { ...validResponse.report, findings: [] },
      candidateMetadataWarnings: [],
    });

    expect(parsed.report.findings).toEqual([]);
    expect(parsed.candidateMetadataWarnings).toEqual([]);
  });

  it.each([
    ['missing warnings', { ...validResponse, candidateMetadataWarnings: undefined }],
    ['missing candidate completeness', { ...validResponse, preInstallComplete: undefined }],
    ['warnings nested under report', {
      report: { ...validResponse.report, candidateMetadataWarnings: validResponse.candidateMetadataWarnings },
      snapshotFingerprint: validResponse.snapshotFingerprint,
    }],
    ['malformed findings arrays', {
      ...validResponse,
      report: { ...validResponse.report, findings: [{ ...validResponse.report.findings[0], affectedFiles: undefined }] },
    }],
    ['non-array findings', { ...validResponse, report: { ...validResponse.report, findings: null } }],
  ])('rejects %s with a diagnostic error', (_name, payload) => {
    expect(() => parseInstallCompatibility(payload)).toThrow(/compatibility response/i);
  });

  it('returns a diagnostic result for an invalid response without throwing', () => {
    expect(() => validateInstallCompatibility({ ...validResponse, candidateMetadataWarnings: null })).not.toThrow();
    expect(validateInstallCompatibility({ ...validResponse, candidateMetadataWarnings: null })).toMatchObject({
      ok: false,
      error: expect.stringMatching(/candidateMetadataWarnings must be an array/i),
    });
  });
});
