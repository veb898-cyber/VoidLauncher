import { spawn } from 'node:child_process';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { join, resolve } from 'node:path';
import { connectCdp } from './cdp.mjs';

const E2E_FEATURE_MARKER = Buffer.from('VOIDLAUNCHER_E2E_DATA_DIR');
let verifiedExecutable = null;

function assertE2eBuild(exe) {
  if (verifiedExecutable === exe) return;
  const bytes = readFileSync(exe);
  if (!bytes.includes(E2E_FEATURE_MARKER)) {
    throw new Error(
      `E2E executable was built without the e2e feature: ${exe}. `
      + 'Run npm run test:e2e:build (another cargo build may have overwritten it).',
    );
  }
  verifiedExecutable = exe;
}

export function appExecutable() {
  return process.env.VOIDLAUNCHER_E2E_EXE
    ? resolve(process.env.VOIDLAUNCHER_E2E_EXE)
    : resolve('src-tauri/target/debug/voidlauncher.exe');
}

async function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = server.address().port;
      server.close(() => resolvePort(port));
    });
  });
}

export async function launchApp({ dataDir, modrinthApi, rootDir }) {
  const exe = appExecutable();
  if (!existsSync(exe)) {
    throw new Error(`E2E executable not found: ${exe}. Run npm run test:e2e:build.`);
  }
  assertE2eBuild(exe);
  const port = await freePort();
  const webviewData = join(rootDir, 'webview2');
  mkdirSync(webviewData, { recursive: true });
  const child = spawn(exe, [], {
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      WEBVIEW2_USER_DATA_FOLDER: webviewData,
      VOIDLAUNCHER_E2E_DATA_DIR: dataDir,
      VOIDLAUNCHER_E2E_MODRINTH_API: modrinthApi,
      VOIDLAUNCHER_E2E_MUTEX: `Local\\VoidLauncher.E2E.${process.pid}.${port}`,
      RUST_BACKTRACE: '1',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: false,
  });
  let stdout = '';
  let stderr = '';
  child.stdout.on('data', (chunk) => { stdout += chunk.toString(); });
  child.stderr.on('data', (chunk) => { stderr += chunk.toString(); });
  let exited = false;
  child.once('exit', () => { exited = true; });

  try {
    const cdp = await connectCdp(port, 45000);
    return {
      child,
      cdp,
      port,
      logs: () => ({ stdout, stderr }),
      async stop() {
        try {
          await cdp.close();
        } catch {
          // ignore
        }
        if (!exited) {
          killTree(child);
          const deadline = Date.now() + 10000;
          while (!exited && Date.now() < deadline) {
            await new Promise((resolveWait) => setTimeout(resolveWait, 100));
          }
        }
      },
    };
  } catch (error) {
    killTree(child);
    throw new Error(
      `${error.message}\nstdout:\n${stdout}\nstderr:\n${stderr}`,
    );
  }
}

function killTree(child) {
  if (process.platform === 'win32') {
    spawnSync('taskkill', ['/pid', String(child.pid), '/t', '/f'], { stdio: 'ignore' });
    return;
  }
  child.kill('SIGKILL');
}

export function collectArtifacts({ dataDir, artifactDir, app }) {
  mkdirSync(artifactDir, { recursive: true });
  const logPath = join(dataDir, 'logs', 'launcher.log');
  if (existsSync(logPath)) {
    cpSync(logPath, join(artifactDir, 'launcher.log'));
  }
  const appLog = app?.logs?.();
  if (appLog) {
    writeFileSync(
      join(artifactDir, 'process.log'),
      `stdout:\n${appLog.stdout}\n\nstderr:\n${appLog.stderr}`,
    );
  }
}
