import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import path from "node:path";

const exePath =
  process.argv[2] ||
  "d:\\Documents\\Project\\Capsule Taksbar\\release\\capsule-bar.exe";
const outDir =
  process.argv[3] ||
  "C:\\Users\\kino\\.gemini\\antigravity\\brain\\7638f35e-71ef-4fa4-b697-0c17a6a7b43e";

async function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function fetchTarget() {
  for (let i = 0; i < 30; i++) {
    try {
      const res = await fetch("http://127.0.0.1:9333/json");
      const list = await res.json();
      const page = list.find(
        (t) => t.type === "page" && t.url && t.url.includes("tauri.localhost")
      );
      if (page) return page;
    } catch {}
    await sleep(400);
  }
  return null;
}

class CdpClient {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.id = 0;
    this.pending = new Map();
    this.errors = [];
    this.consoleLogs = [];
  }

  async connect() {
    await new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = reject;
    });
    this.ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
      } else if (msg.method === "Runtime.exceptionThrown") {
        this.errors.push(
          msg.params.exceptionDetails?.exception?.description ||
            msg.params.exceptionDetails?.text ||
            "Unknown exception"
        );
      } else if (msg.method === "Runtime.consoleAPICalled") {
        const text = (msg.params.args || [])
          .map((a) => a.value ?? a.description ?? "")
          .join(" ");
        this.consoleLogs.push(`[${msg.params.type}] ${text}`);
        if (msg.params.type === "error") this.errors.push(text);
      }
    };
  }

  send(method, params = {}) {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async evalJson(expr) {
    const res = await this.send("Runtime.evaluate", {
      expression: `(async () => JSON.stringify(await (async () => { ${expr} })()))()`,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(
        res.exceptionDetails.exception?.description || res.exceptionDetails.text
      );
    }
    return JSON.parse(res.result.value);
  }

  async screenshot(filePath) {
    const res = await this.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(filePath, Buffer.from(res.data, "base64"));
  }

  close() {
    this.ws.close();
  }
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
  const target = await fetchTarget();
  if (!target) {
    console.error("FAIL: Could not connect to WebView2 CDP target");
    process.exit(2);
  }
  console.log(`TARGET: ${target.url} | title=${target.title}`);
  const cdp = new CdpClient(target.webSocketDebuggerUrl);
  await cdp.connect();
  await cdp.send("Runtime.enable");
  await cdp.send("Page.enable");
  await sleep(600);

  // Measure initial state + capture screenshot of all 3 modes
  const modes = ["music", "shelf", "utility"];
  for (const mode of modes) {
    const info = await cdp.evalJson(`
      const btn = document.querySelector('[role="tab"][data-mode="${mode}"]');
      if (btn) btn.click();
      return new Promise(r => setTimeout(() => {
        const shell = document.getElementById('waybar-shell');
        const rect = shell ? shell.getBoundingClientRect() : null;
        r({
          mode: "${mode}",
          selectedTab: document.querySelector('[role="tab"][aria-selected="true"]')?.id,
          theme: document.documentElement.dataset.theme,
          winW: window.innerWidth,
          winH: window.innerHeight,
          scrollW: document.documentElement.scrollWidth,
          scrollH: document.documentElement.scrollHeight,
          overflowX: document.documentElement.scrollWidth > window.innerWidth,
          overflowY: document.documentElement.scrollHeight > window.innerHeight,
          shellRect: rect ? { w: rect.width, h: rect.height } : null,
          lyricText: document.getElementById('lyric-text')?.textContent,
          shelfItems: document.querySelectorAll('#shelf-scroller .item-chip').length,
          clipItems: document.querySelectorAll('#clipboard-scroller .item-chip').length
        });
      }, 250));
    `);
    console.log("MODE_CHECK:", JSON.stringify(info));
    await cdp.screenshot(path.join(outDir, `cdp_mode_${mode}.png`));
    if (info.overflowX || info.overflowY) {
      console.error(`RED: Viewport overflow in mode ${mode}`);
      exitCode = 1;
    }
  }

  if (cdp.errors.length > 0) {
    console.error("RED: JS Console/Runtime Errors:", JSON.stringify(cdp.errors));
    exitCode = 1;
  } else {
    console.log("CONSOLE_ERRORS: 0");
  }
  if (cdp.consoleLogs.length > 0) {
    console.log("CONSOLE_LOGS:", JSON.stringify(cdp.consoleLogs));
  }

  cdp.close();
} catch (err) {
  console.error("DIAG_ERROR:", err);
  exitCode = 2;
} finally {
  try {
    child.kill("SIGKILL");
  } catch {}
  process.exit(exitCode);
}
