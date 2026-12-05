import { describe, expect, it } from 'vitest';
import { selectionSignatureOf, type SelectionSignatureItem } from './installSelectionSignature';

const base: SelectionSignatureItem[] = [
  {
    source: 'modrinth',
    projectId: 'sodium',
    versionId: 'sodium-v1',
    fileId: 'sodium-file-1',
    sha1: 'a'.repeat(40),
    filename: 'sodium.jar',
    isDependency: false,
  },
  {
    source: 'modrinth',
    projectId: 'fabric-api',
    versionId: 'fabric-api-v2',
    fileId: 'fabric-api-file-2',
    sha1: 'b'.repeat(40),
    filename: 'fabric-api.jar',
    isDependency: true,
  },
];

function clone(items: SelectionSignatureItem[]): SelectionSignatureItem[] {
  return items.map((item) => ({ ...item }));
}

describe('selectionSignatureOf', () => {
  it('is stable for the same selected set', () => {
    expect(selectionSignatureOf(clone(base))).toBe(selectionSignatureOf(base));
  });

  it('changes when the selected version of a mod changes', () => {
    const next = base.map((item) => item.projectId === 'sodium'
      ? { ...item, versionId: 'sodium-v1b', fileId: 'sodium-file-1b', sha1: 'c'.repeat(40) }
      : item);

    expect(selectionSignatureOf(next)).not.toBe(selectionSignatureOf(base));
  });

  it('changes when the dependency batch composition changes', () => {
    const withoutDependency = base.filter((item) => !item.isDependency);
    const extraDependency: SelectionSignatureItem = {
      source: 'modrinth',
      projectId: 'cloth-config',
      versionId: 'cloth-v3',
      fileId: 'cloth-file-3',
      sha1: 'd'.repeat(40),
      filename: 'cloth-config.jar',
      isDependency: true,
    };

    expect(selectionSignatureOf(withoutDependency)).not.toBe(selectionSignatureOf(base));
    expect(selectionSignatureOf([...clone(base), extraDependency])).not.toBe(selectionSignatureOf(base));
  });

  it('changes when a mod becomes a resolved dependency instead of a root candidate', () => {
    const next = base.map((item) => item.projectId === 'sodium'
      ? { ...item, isDependency: true }
      : item);

    expect(selectionSignatureOf(next)).not.toBe(selectionSignatureOf(base));
  });

  it('changes when the provider, file id or checksum changes', () => {
    const providerChanged = base.map((item) => item.projectId === 'sodium'
      ? { ...item, source: 'curseforge' }
      : item);
    const fileChanged = base.map((item) => item.projectId === 'sodium'
      ? { ...item, fileId: 'sodium-file-9' }
      : item);
    const checksumChanged = base.map((item) => item.projectId === 'sodium'
      ? { ...item, sha1: 'e'.repeat(40) }
      : item);

    expect(selectionSignatureOf(providerChanged)).not.toBe(selectionSignatureOf(base));
    expect(selectionSignatureOf(fileChanged)).not.toBe(selectionSignatureOf(base));
    expect(selectionSignatureOf(checksumChanged)).not.toBe(selectionSignatureOf(base));
  });
});
