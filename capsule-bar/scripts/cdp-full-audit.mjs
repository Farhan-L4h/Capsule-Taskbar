import { spawn } from "node:child_process";
import { writeFileSync, unlinkSync } from "node:fs";
import path from "node:path";

const exePath =
  process.argv[2] ||
  "d:\\Documents\\Project\\Capsule Taksbar\\release\\capsule-bar.exe";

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

class Cdp {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.id = 0;
    this.pending = new Map();
    this.errors = [];
  }
  async connect() {
    await new Promise((res, rej) => {
      this.ws.onopen = res;
      this.ws.onerror = rej;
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
            msg.params.exceptionDetails?.text
        );
      }
    };
    await this.send("Runtime.enable");
  }
  send(method, params = {}) {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`TIMEOUT:${method}`)), 5000);
      this.pending.set(id, {
        resolve: (v) => {
          clearTimeout(t);
          resolve(v);
        },
        reject: (e) => {
          clearTimeout(t);
          reject(e);
        },
      });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async evalAsync(body) {
    const r = await this.send("Runtime.evaluate", {
      expression: `(async () => { try { const v = await (async () => { ${body} })(); return JSON.stringify({ ok: true, value: v }); } catch (e) { return JSON.stringify({ ok: false, error: String(e) }); } })()`,
      awaitPromise: true,
      returnByValue: true,
    });
    return JSON.parse(r.result.value);
  }
  close() {
    this.ws.close();
  }
}

const tempFile = path.join(process.env.TEMP || "C:\\Temp", "capsule_audit_test.txt");
writeFileSync(tempFile, "capsule audit test");

const child = spawn(exePath, [], {
  cwd: path.dirname(exePath),
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9333",
  },
  stdio: "ignore",
});

const results = [];
function record(name, pass, detail) {
  results.push({ name, pass, detail });
  console.log(`${pass ? "PASS" : "FAIL"} | ${name} | ${JSON.stringify(detail)}`);
}

try {
  let capPage = null;
  for (let i = 0; i < 25 && !capPage; i++) {
    await sleep(400);
    capPage = (await listPages()).find((p) => p.url?.includes("tauri.localhost"));
  }
  if (!capPage) throw new Error("Capsule WebView2 target not found");

  const cdp = new Cdp(capPage.webSocketDebuggerUrl);
  await cdp.connect();
  await sleep(500);

  // 1. Bootstrap state
  const boot = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('get_bootstrap_state')`);
  record("bootstrap_state", boot.ok && !!boot.value?.settings, boot.ok ? boot.value.settings : boot.error);

  // 2. Mode switching
  for (const m of ["shelf", "utility", "music"]) {
    const r = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('set_active_mode', { mode: '${m}' })`);
    record(`set_active_mode(${m})`, r.ok && r.value === m, r);
  }

  // 3. Shelf add, pin, unpin, remove
  const escaped = tempFile.replace(/\\/g, "\\\\");
  const addRes = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('shelf_add_paths', { paths: ['${escaped}'], permanent: false })`);
  const addedId = addRes.value?.temporaryShelf?.[0]?.id;
  record("shelf_add_temp", addRes.ok && !!addedId, { count: addRes.value?.temporaryShelf?.length, addedId });

  if (addedId) {
    const pinRes = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('shelf_toggle_pin', { id: '${addedId}' })`);
    const pinnedOk = pinRes.ok && pinRes.value?.permanentShelf?.some((x) => x.id === addedId);
    record("shelf_toggle_pin_to_perm", pinnedOk, { permCount: pinRes.value?.permanentShelf?.length });

    const remRes = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('shelf_remove_item', { id: '${addedId}' })`);
    const remOk = remRes.ok && !remRes.value?.permanentShelf?.some((x) => x.id === addedId);
    record("shelf_remove_item", remOk, { permCount: remRes.value?.permanentShelf?.length });
  }

  // 4. Open Settings window (1st open -> close -> 2nd reopen!)
  const set1 = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('open_settings_window')`);
  await sleep(900);
  let setPage = (await listPages()).find((p) => p.url?.includes("settings.html"));
  record("settings_open_first", set1.ok && !!setPage, { invoke: set1, foundUrl: setPage?.url });

  if (setPage) {
    const setCdp = new Cdp(setPage.webSocketDebuggerUrl);
    await setCdp.connect();
    // Test live settings update (font size, accent, autoWidth)
    const updRes = await setCdp.evalAsync(`
      const boot = await window.__TAURI_INTERNALS__.invoke('get_bootstrap_state');
      const s = boot.settings;
      const updated = await window.__TAURI_INTERNALS__.invoke('update_settings', {
        patch: {
          autoWidth: true,
          minWidthDip: s.minWidthDip,
          preferredWidthDip: s.preferredWidthDip,
          maxWidthDip: s.maxWidthDip,
          capsuleHeightDip: s.capsuleHeightDip,
          cornerRadiusPx: s.cornerRadiusPx,
          fontSizePx: 13,
          spectrumWidthPx: 72,
          spectrumBars: 18,
          showSpectrum: true,
          showMediaControls: true,
          animateLyrics: true,
          opacityPercent: 95,
          accentColor: '#6ee7b7',
          theme: s.theme,
          hideOnFullscreen: s.hideOnFullscreen,
          maxClipboardItems: s.maxClipboardItems,
          autostart: s.autostart
        }
      });
      // Reset back cleanly
      const reset = await window.__TAURI_INTERNALS__.invoke('reset_settings');
      return { updatedFont: updated.fontSizePx, updatedAccent: updated.accentColor, resetFont: reset.fontSizePx };
    `);
    record("settings_live_update_and_reset", updRes.ok && updRes.value?.updatedFont === 13 && updRes.value?.resetFont === 12, updRes);

    // Fire close without awaiting on the closing socket
    setCdp.ws.send(JSON.stringify({
      id: 999,
      method: "Runtime.evaluate",
      params: { expression: "window.__TAURI_INTERNALS__.invoke('plugin:window|close', { label: 'settings' })" }
    }));
    await sleep(900);
    setCdp.close();
    const afterClose = (await listPages()).find((p) => p.url?.includes("settings.html"));
    record("settings_close_destroys", !afterClose, { stillOpen: !!afterClose });

    // Reopen settings a 2nd time!
    const set2 = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('open_settings_window')`);
    await sleep(900);
    const setPage2 = (await listPages()).find((p) => p.url?.includes("settings.html"));
    record("settings_reopen_second", set2.ok && !!setPage2, { invoke: set2, foundUrl: setPage2?.url });
  }

  // 4b. Test responsive dynamic width command
  const dynRes = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('set_dynamic_width_dip', { widthDip: 360 })`);
  record("responsive_dynamic_width_ipc", dynRes.ok, dynRes);

  // 5. Native Windows Snip (ms-screenclip:) invokes cleanly without spawning a heavy custom WebView
  const snipOpen = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('open_snip_overlay')`);
  await sleep(300);
  const snipPage = (await listPages()).find((p) => p.url?.includes("snip.html"));
  record("windows_native_snip_launch", snipOpen.ok && !snipPage, { invoke: snipOpen, noCustomWebview: !snipPage });

  // 6. Fullscreen screenshot (note: may fail in isolated desktop sandbox with invalid DC, check error cleanly)
  const fullShot = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('take_fullscreen_screenshot')`);
  record("take_fullscreen_screenshot", fullShot.ok, fullShot.ok ? fullShot.value?.preview : fullShot.error);

  // 7. Media control
  const medCtrl = await cdp.evalAsync(`return await window.__TAURI_INTERNALS__.invoke('media_control', { action: 'play_pause' })`);
  record("media_control", medCtrl.ok, medCtrl);

  record("zero_runtime_exceptions", cdp.errors.length === 0, cdp.errors);
  cdp.close();
} catch (err) {
  console.error("AUDIT_FATAL:", err);
  process.exitCode = 2;
} finally {
  try {
    unlinkSync(tempFile);
  } catch {}
  try {
    child.kill("SIGKILL");
  } catch {}
  const failed = results.filter((r) => !r.pass);
  console.log(`\nSUMMARY: ${results.length - failed.length}/${results.length} passed`);
  if (failed.length > 0) process.exitCode = 1;
}
