import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { InstallCompatibility } from '../../lib/installCompatibilityContract';
import type { UpdateInfo } from '../../stores/updateCheckStore';
import {
  UpdateCompatibilityReview,
  type UpdateCompatibilityReviewProps,
} from './UpdateCompatibilityReview';

function update(overrides: Partial<UpdateInfo> = {}): UpdateInfo {
  return {
    name: 'Sodium',
    oldVersion: '0.9.2',
    newVersion: '0.9.4',
    downloadUrl: 'https://example.invalid/sodium-0.9.4.jar',
    filename: 'sodium-0.9.4.jar',
    oldFilename: 'sodium-0.9.2.jar',
    projectId: 'sodium-project',
    versionId: 'sodium-0.9.4',
    expectedSha1: 'a'.repeat(40),
    provider: 'modrinth',
    fileId: null,
    ...overrides,
  };
}

function compatibility(overrides: Partial<InstallCompatibility> = {}): InstallCompatibility {
  return {
    report: { complete: true, filesAnalyzed: 2, findings: [] },
    snapshotFingerprint: 'snapshot',
    candidateMetadataWarnings: [],
    preInstallFindings: [],
    preInstallComplete: true,
    ...overrides,
  };
}

function render(overrides: Partial<UpdateCompatibilityReviewProps> = {}): string {
  return renderToStaticMarkup(createElement(UpdateCompatibilityReview, {
    updates: [update()],
    compatibility: compatibility(),
    busy: false,
    error: null,
    applying: false,
    progress: null,
    allowConfirmedConflicts: false,
    onAllowConfirmedConflictsChange: () => {},
    ...overrides,
  }));
}

describe('UpdateCompatibilityReview', () => {
  it('shows which mod is updated and from which version to which', () => {
    const html = render();
    expect(html).toContain('Updating Sodium');
    expect(html).toContain('0.9.2');
    expect(html).toContain('0.9.4');
    expect(html).toContain('Check whether the new versions introduce conflicts');
    expect(html).toContain('No known compatibility problems found');
  });

  it('shows one combined overview for a batch of updates', () => {
    const html = render({
      updates: [
        update(),
        update({
          name: 'Lithium',
          projectId: 'lithium',
          oldVersion: '0.12.1',
          newVersion: '0.13.0',
          oldFilename: 'lithium-0.12.1.jar',
          filename: 'lithium-0.13.0.jar',
        }),
      ],
    });
    expect(html).toContain('Updating selected mods (2)');
    expect(html.match(/Sodium/g)).toHaveLength(1);
    expect(html.match(/Lithium/g)).toHaveLength(1);
    expect(html).toContain('0.12.1');
    expect(html).toContain('0.13.0');
  });

  it('renders the shared compatibility card inside the update context', () => {
    const html = render({
      compatibility: compatibility({
        preInstallComplete: false,
        preInstallFindings: [{
          status: 'potential',
          kind: 'dependency',
          reason: 'dependency_version_unverified',
          source: { name: 'Sodium', role: 'candidate', versions: ['0.9.4'] },
          related: [{ name: 'Fabric API', role: 'installed', versions: ['0.92.0'] }],
          participants: [],
          requirement: null,
        }],
      }),
    });
    expect(html).toContain('A compatibility problem is possible');
    expect(html).toContain('Sodium needs Fabric API');
    expect(html).toContain('(0.92.0)');
  });

  it('shows analysis progress and update progress separately', () => {
    const busy = render({ compatibility: null, busy: true });
    expect(busy).toContain('Checking the installed mods and the complete install plan');

    const applying = render({
      applying: true,
      progress: { current: 1, total: 2 },
    });
    expect(applying).toContain('Updating 1/2');
    expect(applying).toContain('50%');
  });

  it('keeps the review error visible instead of showing a clear result', () => {
    const html = render({ compatibility: null, error: 'provider offline' });
    expect(html).toContain('The review could not be completed');
    expect(html).toContain('provider offline');
    expect(html).not.toContain('No known compatibility problems found');
  });
});
