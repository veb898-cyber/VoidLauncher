import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';

// Builds the real application with the test-only `e2e` feature and an empty
// window list. `lib.rs` then creates the main window through the Tauri/WebView2
// API with `additionalBrowserArgs` and `data_directory`. Passing those through
// the API matters on elevated Windows processes (for example the GitHub Actions
// runner): WebView2 150+ ignores WEBVIEW2_* argument/provider overrides there.
const repoRoot = resolve(import.meta.dirname, '..');
const result = spawnSync(
  'cargo',
  [
    'build',
    '--manifest-path', 'src-tauri/Cargo.toml',
    '--features', 'custom-protocol,e2e',
  ],
  {
    cwd: repoRoot,
    stdio: 'inherit',
    shell: process.platform === 'win32',
    env: {
      ...process.env,
      TAURI_CONFIG: JSON.stringify({ app: { windows: [] } }),
    },
  },
);

if (result.error) {
  console.error(result.error);
  process.exit(1);
}
process.exit(result.status ?? 1);
