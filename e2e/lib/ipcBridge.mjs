/**
 * Test-only Tauri IPC bridge for deterministic page-asset hydration scenarios.
 *
 * Tauri's custom-protocol IPC uses fetch() to http://ipc.localhost, which the
 * production CSP blocks (connect-src 'self'), so after the first startup
 * invoke the runtime permanently falls back to window.ipc.postMessage. That
 * leaves no writable hook for E2E tests to control a command response.
 *
 * This helper installs a fetch wrapper before any document script runs (via
 * CDP Page.addScriptToEvaluateOnNewDocument + one reload). It keeps IPC on
 * the fetch path by answering only the commands a test explicitly controls
 * and forwarding every other command through the native postMessage channel
 * with the real invoke key, so all ordinary backend behavior is preserved.
 * The production CSP, app code, and Rust commands are untouched.
 */
function ipcBridgeBootstrap({ responses, gateAssets }) {
  window.__vlE2E = {
    assetCalls: [],
    openerCalls: [],
    errors: [],
    forwarded: [],
    pendingAssets: [],
    released: !gateAssets,
    responses,
    releaseAssets() {
      this.released = true;
      const pending = this.pendingAssets;
      this.pendingAssets = [];
      for (const deliver of pending) deliver();
      return pending.length;
    },
  };

  const originalFetch = window.fetch.bind(window);

  function okResponse(value) {
    return new Response(JSON.stringify(value === undefined ? null : value), {
      status: 200,
      headers: {
        'content-type': 'application/json',
        'Tauri-Response': 'ok',
      },
    });
  }

  function errorResponse(message) {
    return new Response(JSON.stringify(message), {
      status: 200,
      headers: {
        'content-type': 'application/json',
        'Tauri-Response': 'error',
      },
    });
  }

  function assetResponse(url) {
    const entry = Object.prototype.hasOwnProperty.call(responses, url)
      ? responses[url]
      : { kind: 'error', message: `unexpected asset request: ${url}` };
    if (entry.kind === 'error') return errorResponse(entry.message);
    return okResponse(entry.value);
  }

  window.fetch = function vlE2EBridgeFetch(input, init) {
    const url = typeof input === 'string' ? input : input?.url ?? String(input);
    let parsed;
    try {
      parsed = new URL(url);
    } catch {
      return originalFetch(input, init);
    }
    if (parsed.hostname !== 'ipc.localhost') return originalFetch(input, init);

    const cmd = decodeURIComponent(parsed.pathname.replace(/^\/+/, ''));
    try {
      const headers = new Headers(init?.headers ? init.headers : {});
      const callback = Number(headers.get('Tauri-Callback'));
      const error = Number(headers.get('Tauri-Error'));
      const invokeKey = headers.get('Tauri-Invoke-Key') || '';
      let payload = {};
      if (typeof init?.body === 'string') {
        try {
          payload = JSON.parse(init.body);
        } catch {
          payload = {};
        }
      }

      if (cmd === 'cmd_fetch_page_asset') {
        const target = payload && typeof payload.url === 'string' ? payload.url : '';
        window.__vlE2E.assetCalls.push(target);
        if (gateAssets && !window.__vlE2E.released) {
          return new Promise((resolve) => {
            window.__vlE2E.pendingAssets.push(() => resolve(assetResponse(target)));
          });
        }
        return Promise.resolve(assetResponse(target));
      }

      if (cmd === 'plugin:opener|open_url') {
        window.__vlE2E.openerCalls.push(
          payload && typeof payload.url === 'string' ? payload.url : '',
        );
        return Promise.resolve(okResponse(null));
      }

      const extraHeaders = {};
      headers.forEach((value, key) => {
        const lower = key.toLowerCase();
        if (
          lower !== 'content-type'
          && lower !== 'tauri-callback'
          && lower !== 'tauri-error'
          && lower !== 'tauri-invoke-key'
        ) {
          extraHeaders[key] = value;
        }
      });
      const options = { customProtocolIpcBlocked: true };
      if (Object.keys(extraHeaders).length > 0) options.headers = extraHeaders;
      window.__vlE2E.forwarded.push(cmd);
      window.ipc.postMessage(JSON.stringify({
        cmd,
        callback,
        error,
        payload,
        options,
        __TAURI_INVOKE_KEY__: invokeKey,
      }));
      // The native IPC callback resolves the real Tauri invoke promise; this
      // fetch promise is intentionally left pending so the runtime never
      // treats it as a failed custom-protocol fetch and falls back.
      return new Promise(() => {});
    } catch (bridgeError) {
      window.__vlE2E.errors.push(String(bridgeError));
      return Promise.reject(bridgeError);
    }
  };
}

export async function installIpcBridge(cdp, { responses = {}, gateAssets = true } = {}) {
  const payload = { responses, gateAssets };
  const source = `(${ipcBridgeBootstrap.toString()})(${JSON.stringify(payload)});`;
  await cdp.send('Page.enable');
  await cdp.send('Page.addScriptToEvaluateOnNewDocument', { source });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      stop();
      reject(new Error('Timed out waiting for page reload after installing IPC bridge'));
    }, 30000);
    const stop = cdp.onEvent('Page.loadEventFired', () => {
      clearTimeout(timer);
      stop();
      resolve();
    });
    cdp.send('Page.reload', { ignoreCache: true }).catch((error) => {
      clearTimeout(timer);
      stop();
      reject(error);
    });
  });
}
