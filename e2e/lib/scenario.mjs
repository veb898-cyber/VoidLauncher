import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { writeConfig } from './fixtures.mjs';
import { startProvider } from './provider.mjs';

async function removeTempRoot(root) {
  // WebView2 and Windows Defender can keep a handle on the profile for a few
  // seconds after the process tree exits. Retry, then leave the directory to
  // the OS instead of turning a passing UI test into a cleanup failure.
  for (let attempt = 0; attempt < 60; attempt += 1) {
    try {
      rmSync(root, { recursive: true, force: true });
      return;
    } catch (error) {
      const retryable = ['EBUSY', 'ENOTEMPTY', 'EPERM', 'EACCES'].includes(error?.code);
      if (!retryable) {
        console.warn(`[e2e] could not remove temporary directory ${root}: ${error?.message ?? error}`);
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
  console.warn(`[e2e] could not remove temporary directory: ${root}`);
}

export async function createScenario({ name, artifactName }) {
  const root = mkdtempSync(join(tmpdir(), 'voidlauncher-e2e-'));
  try {
    const dataDir = join(root, 'data');
    const artifactDir = join(process.cwd(), 'e2e-artifacts', artifactName ?? name);
    // Never leave diagnostics from an earlier run next to a fresh failure.
    rmSync(artifactDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    mkdirSync(artifactDir, { recursive: true });
    writeConfig(dataDir);
    const provider = await startProvider();
    return {
      root,
      dataDir,
      artifactDir,
      provider,
      instanceName: name,
      async cleanup() {
        await provider.close().catch(() => {});
        await removeTempRoot(root);
      },
    };
  } catch (error) {
    await removeTempRoot(root);
    throw error;
  }
}
