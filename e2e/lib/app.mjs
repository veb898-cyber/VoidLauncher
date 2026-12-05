import { spawn } from 'node:child_process';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { connectCdp } from './cdp.mjs';

const E2E_FEATURE_MARKER = Buffer.from('VOIDLAUNCHER_E2E_DATA_DIR');
const E2E_DEBUG_MARKER = Buffer.from('--remote-debugging-port=0');
let verifiedExecutable = null;

function assertE2eBuild(exe) {
  if (verifiedExecutable === exe) return;
  const bytes = readFileSync(exe);
  if (!bytes.includes(E2E_FEATURE_MARKER) || !bytes.includes(E2E_DEBUG_MARKER)) {
    throw new Error(
      `E2E executable was not built by e2e/build.mjs: ${exe}. `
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

async function waitForDebugPort(webviewData, exited, timeoutMs = 60000) {
  const candidates = [
    join(webviewData, 'EBWebView', 'DevToolsActivePort'),
    join(webviewData, 'DevToolsActivePort'),
  ];
  const started = Date.now();
  let last = 'port file has not been created yet';
  while (Date.now() - started < timeoutMs) {
    if (exited()) {
      throw new Error('Application exited before opening the WebView2 debugging port');
    }
    for (const file of candidates) {
      try {
        const text = readFileSync(file, 'utf8').trim();
        const first = text.split(/\r?\n/)[0] ?? '';
        const port = Number(first);
        if (Number.isInteger(port) && port > 0 && port < 65536) return port;
        last = `${file} contains ${JSON.stringify(text.slice(0, 80))}`;
      } catch (error) {
        if (error?.code !== 'ENOENT') last = `${file}: ${error?.code ?? error}`;
      }
    }
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  throw new Error(`WebView2 debugging port was not created within ${timeoutMs}ms (${last})`);
}

function writeLaunchDiagnostics({
  artifactDir, rootDir, dataDir, webviewData, stdout, stderr, exitCode,
}) {
  if (!artifactDir) return;
  mkdirSync(artifactDir, { recursive: true });
  const portFiles = [
    join(webviewData, 'EBWebView', 'DevToolsActivePort'),
    join(webviewData, 'DevToolsActivePort'),
  ].map((file) => `${file}: ${existsSync(file) ? 'exists' : 'missing'}`);
  writeFileSync(join(artifactDir, 'launch.log'), [
    `exe=${appExecutable()}`,
    `rootDir=${rootDir}`,
    `dataDir=${dataDir}`,
    `webviewData=${webviewData}`,
    `exitCode=${exitCode ?? 'still running'}`,
    ...portFiles,
    '',
    'stdout:',
    stdout,
    '',
    'stderr:',
    stderr,
  ].join('\n'));
  const webviews = spawnSync(
    'tasklist',
    ['/v', '/fi', 'IMAGENAME eq msedgewebview2.exe'],
    { encoding: 'utf8' },
  );
  const launchers = spawnSync(
    'tasklist',
    ['/v', '/fi', 'IMAGENAME eq voidlauncher.exe'],
    { encoding: 'utf8' },
  );
  writeFileSync(join(artifactDir, 'processes.txt'), [
    webviews.stdout ?? '',
    launchers.stdout ?? '',
    webviews.stderr ?? '',
    launchers.stderr ?? '',
  ].join('\n'));
}

export async function launchApp({ dataDir, modrinthApi, rootDir, artifactDir }) {
  const exe = appExecutable();
  if (!existsSync(exe)) {
    throw new Error(`E2E executable not found: ${exe}. Run npm run test:e2e:build.`);
  }
  assertE2eBuild(exe);
  const webviewData = join(rootDir, 'webview2');
  mkdirSync(webviewData, { recursive: true });
  const child = spawn(exe, [], {
    env: {
      ...process.env,
      VOIDLAUNCHER_E2E_DATA_DIR: dataDir,
      VOIDLAUNCHER_E2E_WEBVIEW_DIR: webviewData,
      VOIDLAUNCHER_E2E_MODRINTH_API: modrinthApi,
      VOIDLAUNCHER_E2E_MUTEX: `Local\\VoidLauncher.E2E.${process.pid}.${Date.now()}`,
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
  let exitCode = null;
  child.once('exit', (code) => {
    exited = true;
    exitCode = code;
  });

  try {
    const port = await waitForDebugPort(webviewData, () => exited);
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
    collectArtifacts({ dataDir, artifactDir });
    writeLaunchDiagnostics({
      artifactDir, rootDir, dataDir, webviewData, stdout, stderr, exitCode,
    });
    killTree(child);
    throw new Error(
      `${error.message}\nstdout:\n${stdout}\nstderr:\n${stderr}\nexitCode=${exitCode}`,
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
  if (!artifactDir) return;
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
