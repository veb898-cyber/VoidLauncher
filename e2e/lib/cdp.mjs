import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname } from 'node:path';

export async function connectCdp(port, timeoutMs = 30000, exitReason = null) {
  const started = Date.now();
  let page;
  let lastTargetError = null;
  while (Date.now() - started < timeoutMs) {
    const reason = exitReason?.();
    if (reason) {
      throw new Error(`Application exited before CDP became ready${reason}`);
    }
    try {
      const response = await fetch(
        `http://127.0.0.1:${port}/json/list`,
        { signal: AbortSignal.timeout(2000) },
      );
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const targets = await response.json();
      if (!Array.isArray(targets)) throw new Error('unexpected /json/list payload');
      page = targets.find((target) => target.type === 'page');
      if (page) break;
      lastTargetError = new Error('no page target in /json/list');
    } catch (error) {
      lastTargetError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  if (!page) {
    throw new Error(
      `WebView2 CDP target not available on port ${port}`
      + ` (${lastTargetError?.message ?? 'no response'})`,
    );
  }

  const ws = new WebSocket(page.webSocketDebuggerUrl);
  let nextId = 1;
  let closedError = null;
  const pending = new Map();
  const eventHandlers = new Map();
  const failPending = (error) => {
    closedError = closedError ?? error;
    for (const [id, entry] of pending) {
      pending.delete(id);
      entry.reject(closedError);
    }
  };
  ws.onmessage = (event) => {
    let message;
    try {
      message = JSON.parse(event.data);
    } catch {
      return;
    }
    if (!message.id) {
      const handlers = message.method ? eventHandlers.get(message.method) : null;
      if (handlers) {
        for (const handler of handlers) {
          try { handler(message.params ?? {}); } catch { /* test listener */ }
        }
      }
      return;
    }
    if (!pending.has(message.id)) return;
    const { resolve, reject } = pending.get(message.id);
    pending.delete(message.id);
    if (message.error) reject(new Error(JSON.stringify(message.error)));
    else resolve(message.result);
  };
  await new Promise((resolve, reject) => {
    let opened = false;
    const timer = setTimeout(() => {
      reject(new Error('CDP WebSocket did not open within 10000ms'));
      try { ws.close(); } catch { /* ignore */ }
    }, 10000);
    ws.onopen = () => {
      opened = true;
      clearTimeout(timer);
      resolve();
    };
    ws.onclose = () => {
      clearTimeout(timer);
      if (!opened) reject(new Error('CDP WebSocket closed before opening'));
      failPending(new Error('CDP WebSocket closed'));
    };
    ws.onerror = (event) => {
      clearTimeout(timer);
      const error = new Error(`CDP WebSocket error${event?.message ? `: ${event.message}` : ''}`);
      if (!opened) reject(error);
      failPending(error);
    };
  });

  function send(method, params = {}) {
    if (closedError) return Promise.reject(closedError);
    const id = nextId++;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject });
      try {
        ws.send(JSON.stringify({ id, method, params }));
      } catch (error) {
        pending.delete(id);
        reject(error);
      }
    });
  }

  async function evaluate(expression) {
    const result = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
      userGesture: true,
    });
    if (result.exceptionDetails) {
      throw new Error(`CDP evaluation failed: ${JSON.stringify(result.exceptionDetails)}`);
    }
    return result.result.value;
  }

  async function waitFor(expression, timeoutMs = 20000, description = expression) {
    const started = Date.now();
    let last;
    while (Date.now() - started < timeoutMs) {
      if (closedError) throw closedError;
      try {
        last = await evaluate(expression);
        if (last) return last;
      } catch (error) {
        if (closedError) throw closedError;
        last = String(error);
      }
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    throw new Error(`Timed out waiting for ${description}; last=${JSON.stringify(last)}`);
  }

  async function waitForSelector(selector, timeoutMs = 20000) {
    return waitFor(
      `!!document.querySelector(${JSON.stringify(selector)})`,
      timeoutMs,
      `selector ${selector}`,
    );
  }

  async function waitForTestId(testId, timeoutMs = 20000) {
    return waitForSelector(`[data-testid="${testId}"]`, timeoutMs);
  }

  async function clickSelector(selector) {
    const found = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return null;
      element.scrollIntoView({ block: 'center', inline: 'center' });
      const rect = element.getBoundingClientRect();
      return {
        x: rect.left + rect.width / 2,
        y: rect.top + rect.height / 2,
        width: rect.width,
        height: rect.height,
        text: (element.innerText || '').trim().slice(0, 120),
      };
    })()`);
    if (!found) throw new Error(`Element not found: ${selector}`);
    if (found.width > 0 && found.height > 0) {
      await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: found.x, y: found.y });
      await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: found.x, y: found.y, button: 'left', clickCount: 1 });
      await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: found.x, y: found.y, button: 'left', clickCount: 1 });
    } else {
      await evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    }
    return found;
  }

  async function clickTestId(testId) {
    return clickSelector(`[data-testid="${testId}"]`);
  }

  async function clickByText(selector, text) {
    const found = await evaluate(`(() => {
      const wanted = ${JSON.stringify(text)};
      const element = [...document.querySelectorAll(${JSON.stringify(selector)})]
        .find((item) => (item.innerText || '').includes(wanted));
      if (!element) return null;
      element.scrollIntoView({ block: 'center', inline: 'center' });
      const rect = element.getBoundingClientRect();
      return {
        x: rect.left + rect.width / 2,
        y: rect.top + rect.height / 2,
        width: rect.width,
        height: rect.height,
        text: (element.innerText || '').trim().slice(0, 160),
      };
    })()`);
    if (!found) throw new Error(`Element containing "${text}" not found for ${selector}`);
    if (found.width > 0 && found.height > 0) {
      await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: found.x, y: found.y });
      await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: found.x, y: found.y, button: 'left', clickCount: 1 });
      await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: found.x, y: found.y, button: 'left', clickCount: 1 });
    } else {
      const escaped = JSON.stringify(text);
      await evaluate(`[...document.querySelectorAll(${JSON.stringify(selector)})].find((item) => (item.innerText || '').includes(${escaped}))?.click()`);
    }
    return found;
  }

  async function visible(selector) {
    return evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return false;
      if (typeof element.checkVisibility === 'function') return element.checkVisibility();
      const rect = element.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    })()`);
  }

  async function text(selector = 'body') {
    return evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ''`);
  }

  async function screenshot(path) {
    const shot = await send('Page.captureScreenshot', { format: 'png', fromSurface: true });
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, Buffer.from(shot.data, 'base64'));
    return path;
  }

  function onEvent(method, handler) {
    let handlers = eventHandlers.get(method);
    if (!handlers) {
      handlers = new Set();
      eventHandlers.set(method, handlers);
    }
    handlers.add(handler);
    return () => handlers.delete(handler);
  }

  return {
    send,
    onEvent,
    evaluate,
    waitFor,
    waitForSelector,
    waitForTestId,
    clickSelector,
    clickTestId,
    clickByText,
    visible,
    text,
    screenshot,
    close: () => {
      failPending(new Error('CDP connection closed by test'));
      try {
        ws.close();
      } catch {
        // ignore
      }
    },
  };
}
