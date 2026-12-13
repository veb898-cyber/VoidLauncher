import { beforeEach, describe, expect, it } from 'vitest';
import { useJavaDownloadStore } from './javaDownloadStore';

describe('Java download progress store', () => {
  beforeEach(() => {
    useJavaDownloadStore.getState().clear();
  });

  it('removes only launch-time auto-update failures when the launch ends', () => {
    const store = useJavaDownloadStore.getState();
    store.reportProgress(21, 0, 'Could not update', 'auto_update_error');
    store.reportProgress(17, 42, 'Downloading', 'downloading');

    useJavaDownloadStore.getState().clearStaleAutoUpdateErrors();

    expect(useJavaDownloadStore.getState().active[21]).toBeUndefined();
    expect(useJavaDownloadStore.getState().active[17]?.stage).toBe('downloading');
  });

  it('keeps a real download error that may belong to Settings', () => {
    useJavaDownloadStore.getState().reportProgress(21, 0, 'HTTP 500', 'error');

    useJavaDownloadStore.getState().clearStaleAutoUpdateErrors();

    expect(useJavaDownloadStore.getState().active[21]?.stage).toBe('error');
  });
});
