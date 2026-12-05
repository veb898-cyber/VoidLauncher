import { describe, expect, it } from 'vitest';
import type { UpdateInfo } from '../stores/updateCheckStore';
import {
  buildUpdateReviewRequest,
  canApplyReviewedUpdates,
  updateReplacedFilenames,
  updateReviewCandidates,
  updateReviewNotice,
  updateSelectionSignature,
} from './updateCompatibility';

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

const gate = (overrides: Partial<Parameters<typeof canApplyReviewedUpdates>[0]> = {}) => ({
  reviewedSignature: updateSelectionSignature([update()]),
  currentUpdates: [update()],
  findings: [] as Parameters<typeof canApplyReviewedUpdates>[0]['findings'],
  busy: false,
  hasSnapshot: true,
  allowConfirmed: false,
  ...overrides,
});

describe('updateReviewCandidates', () => {
  it('maps one root candidate per update file', () => {
    const [candidate] = updateReviewCandidates([update()]);
    expect(candidate).toMatchObject({
      project_id: 'sodium-project',
      version_id: 'sodium-0.9.4',
      name: 'Sodium',
      version_label: '0.9.4',
      is_root: true,
      depth: 0,
      provider: 'modrinth',
      file: {
        url: 'https://example.invalid/sodium-0.9.4.jar',
        filename: 'sodium-0.9.4.jar',
        sha1: 'a'.repeat(40),
        file_id: null,
      },
    });
  });

  it('keeps CurseForge file ids and provider', () => {
    const [candidate] = updateReviewCandidates([update({ provider: 'curseforge', fileId: '987' })]);
    expect(candidate.provider).toBe('curseforge');
    expect(candidate.file.file_id).toBe('987');
  });
});

describe('updateReplacedFilenames', () => {
  it('lists every old file once', () => {
    expect(updateReplacedFilenames([
      update(),
      update({ projectId: 'lithium', oldFilename: 'lithium-0.12.jar', filename: 'lithium-0.13.jar' }),
      update({ projectId: 'other', oldFilename: 'sodium-0.9.2.jar' }),
    ])).toEqual(['sodium-0.9.2.jar', 'lithium-0.12.jar']);
  });
});

describe('updateSelectionSignature', () => {
  it('ignores batch order but changes when any reviewed version field changes', () => {
    const first = update();
    const second = update({
      projectId: 'lithium',
      name: 'Lithium',
      oldFilename: 'lithium-0.12.jar',
      filename: 'lithium-0.13.jar',
      versionId: 'lithium-0.13',
      expectedSha1: 'b'.repeat(40),
    });
    const signature = updateSelectionSignature([first, second]);
    expect(updateSelectionSignature([second, first])).toBe(signature);

    expect(updateSelectionSignature([update({ versionId: 'sodium-0.9.5' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ fileId: '42' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ expectedSha1: 'c'.repeat(40) })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ oldFilename: 'sodium-old.jar' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ oldVersion: '0.8.0' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ filename: 'sodium.jar' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ newVersion: '1.0.0' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
    expect(updateSelectionSignature([update({ provider: 'curseforge' })])).not.toBe(
      updateSelectionSignature([update()]),
    );
  });
});

describe('buildUpdateReviewRequest', () => {
  it('keeps a multi-mod update in one analyzer request', () => {
    const request = buildUpdateReviewRequest([
      update(),
      update({
        projectId: 'lithium',
        name: 'Lithium',
        oldFilename: 'lithium-0.12.jar',
        filename: 'lithium-0.13.jar',
        versionId: 'lithium-0.13',
        expectedSha1: 'b'.repeat(40),
      }),
    ]);
    expect(request.candidates).toHaveLength(2);
    expect(request.replacedFilenames).toEqual(['sodium-0.9.2.jar', 'lithium-0.12.jar']);
    expect(request.signature).toBe(updateSelectionSignature([
      update({
        projectId: 'lithium',
        name: 'Lithium',
        oldFilename: 'lithium-0.12.jar',
        filename: 'lithium-0.13.jar',
        versionId: 'lithium-0.13',
        expectedSha1: 'b'.repeat(40),
      }),
      update(),
    ]));
  });
});

describe('updateReviewNotice', () => {
  it('keeps a stopped batch and a stale review visible under the default toast settings', () => {
    expect(updateReviewNotice('snapshotChanged')).toEqual({
      messageKey: 'manager.update_review_snapshot_changed',
      severity: 'error',
    });
    expect(updateReviewNotice('staleReview')).toEqual({
      messageKey: 'manager.update_review_stale',
      severity: 'info',
    });
  });
});

describe('canApplyReviewedUpdates', () => {
  it('allows a clear, current review', () => {
    expect(canApplyReviewedUpdates(gate())).toBe(true);
  });

  it('allows potential and unknown findings under the shared policy', () => {
    expect(canApplyReviewedUpdates(gate({ findings: [{ status: 'potential', reason: 'x' }] }))).toBe(true);
    expect(canApplyReviewedUpdates(gate({ findings: [{ status: 'unknown', reason: 'x' }] }))).toBe(true);
  });

  it('treats a duplicate id as a potential risk, not a blocker', () => {
    expect(canApplyReviewedUpdates(gate({
      findings: [{ status: 'confirmed', reason: 'duplicate_mod_id' }],
    }))).toBe(true);
  });

  it('blocks a confirmed conflict until the user overrides it', () => {
    const findings = [{ status: 'confirmed' as const, reason: 'declared_incompatibility' }];
    expect(canApplyReviewedUpdates(gate({ findings }))).toBe(false);
    expect(canApplyReviewedUpdates(gate({ findings, allowConfirmed: true }))).toBe(true);
  });

  it('keeps an unidentified missing dependency blocking', () => {
    expect(canApplyReviewedUpdates(gate({
      findings: [{ status: 'confirmed', reason: 'missing_dependency' }],
    }))).toBe(false);
  });

  it('blocks a review that no longer matches the update list', () => {
    expect(canApplyReviewedUpdates(gate({
      reviewedSignature: updateSelectionSignature([update({ versionId: 'older' })]),
    }))).toBe(false);
  });

  it('blocks while analysis is running, without a snapshot or without findings', () => {
    expect(canApplyReviewedUpdates(gate({ busy: true }))).toBe(false);
    expect(canApplyReviewedUpdates(gate({ hasSnapshot: false }))).toBe(false);
    expect(canApplyReviewedUpdates(gate({ findings: null }))).toBe(false);
  });
});
