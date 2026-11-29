import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { InstallCompatibilityResults } from './InstallCompatibilityResults';
import type { InstallCompatibility } from '../../lib/installCompatibilityContract';

const report: InstallCompatibility = {
  report: {
    complete: false,
    filesAnalyzed: 1,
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
};

function renderResult(value: InstallCompatibility): string {
  useLanguageStore.setState({ language: 'en' });
  return renderToStaticMarkup(createElement(InstallCompatibilityResults, {
    report: value.report,
    candidateMetadataWarnings: value.candidateMetadataWarnings,
    allowConfirmedConflicts: false,
    onAllowConfirmedConflictsChange: () => {},
  }));
}

describe('InstallCompatibilityResults', () => {
  it('shows metadata warnings and findings with their unknown status', () => {
    const html = renderResult(report);

    expect(html).toContain('Example Mod:');
    expect(html).toContain('could not be downloaded and checksum-verified');
    expect(html).toContain('Not enough information');
    expect(html).toContain('Compatibility could not be fully checked.');
  });

  it('renders empty findings and warnings without throwing', () => {
    const html = renderResult({
      ...report,
      report: { ...report.report, complete: true, findings: [] },
      candidateMetadataWarnings: [],
    });

    expect(html).toContain('No known conflicts were found');
    expect(html).not.toContain('metadata-warnings');
  });
});
