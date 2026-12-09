import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import path from "node:path";

const exePath =
  process.argv[2] ||
  "d:\\Documents\\Project\\Capsule Taksbar\\release\\capsule-bar.exe";
const outDir =
  process.argv[3] ||
  "C:\\Users\\kino\\.gemini\\antigravity\\brain\\7638f35e-71ef-4fa4-b697-0c17a6a7b43e";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function listPages() {
  try {
    const res = await fetch("http://127.0.0.1:9333/json");
    const list = await res.json();
    return list.filter((t) => t.type === "page");
  } catch {
    return [];
  }
}

async function evalOnTarget(wsUrl, expr) {
  const ws = new WebSocket(wsUrl);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = rej;
  });
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      ws.close();
      reject(new Error("CDP_EVAL_TIMEOUT (DEADLOCK)"));
    }, 4000);
    ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id === 1) {
        clearTimeout(timer);
        ws.close();
        resolve(msg.result?.result?.value);
      }
    };
    ws.send(
      JSON.stringify({
        id: 1,
        method: "Runtime.evaluate",
        params: { expression: expr, awaitPromise: true, returnByValue: true },
      })
    );
  });
}

async function screenshotTarget(wsUrl, filePath) {
  const ws = new WebSocket(wsUrl);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = rej;
  });
  const res = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("SCREENSHOT_TIMEOUT")), 4000);
    ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id === 1) {
        clearTimeout(timer);
        ws.close();
        resolve(msg.result);
      }
    };
    ws.send(JSON.stringify({ id: 1, method: "Page.captureScreenshot", params: { format: "png" } }));
  });
  writeFileSync(filePath, Buffer.from(res.data, "base64"));
}

const child = spawn(exePath, [], {
  cwd: path.dirname(exePath),
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9333",
  },
  stdio: "ignore",
});

let exitCode = 0;
try {
  let capsule = null;
  for (let i = 0; i < 25 && !capsule; i++) {
    await sleep(400);
    const pages = await listPages();
    capsule = pages.find((p) => p.url?.includes("tauri.localhost"));
  }
  if (!capsule) {
    console.error("FAIL: Capsule target not found");
    process.exit(2);
  }
  await sleep(500);

  console.log("Invoking open_settings_window on live capsule...");
  try {
    const invRes = await evalOnTarget(
      capsule.webSocketDebuggerUrl,
      `(async () => {
        try {
          const r = await window.__TAURI_INTERNALS__.invoke('open_settings_window');
          return 'OK:' + JSON.stringify(r);
        } catch (e) {
          return 'ERR:' + String(e);
        }
      })()`
    );
    console.log("INVOKE_RESULT:", invRes);
  } catch (e) {
    console.error("RED: Capsule hung after invoking open_settings_window:", e.message);
    exitCode = 1;
  }

  let settingsPage = null;
  for (let i = 0; i < 15 && !settingsPage; i++) {
    await sleep(400);
    const pages = await listPages();
    settingsPage = pages.find((p) => p.url?.includes("settings.html"));
  }

  if (!settingsPage) {
    console.error("RED: Settings window never opened (deadlocked/hung)");
    exitCode = 1;
  } else {
    await sleep(500);
    const val = await evalOnTarget(
      settingsPage.webSocketDebuggerUrl,
      `JSON.stringify({ title: document.title, theme: document.documentElement.dataset.theme, widthVal: document.getElementById('inp-width')?.value })`
    );
    console.log("GREEN: Settings window opened ->", val);
    await screenshotTarget(
      settingsPage.webSocketDebuggerUrl,
      path.join(outDir, "cdp_settings_live.png")
    );
  }
} catch (err) {
  console.error("RED:", err.message);
  exitCode = 1;
} finally {
  try {
    child.kill("SIGKILL");
  } catch {}
  process.exit(exitCode);
}
