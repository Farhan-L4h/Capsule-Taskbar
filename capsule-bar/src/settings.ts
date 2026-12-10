import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

interface AppSettings {
  autoWidth: boolean;
  autoCompactIdle: boolean;
  compactWidthDip: number;
  animationStyle: "smooth-bounce" | "fluid" | "snappy" | "minimal";
  lyricAnimationStyle: "expressive" | "smooth" | "bounce" | "fade" | "glide" | "none";
  blurStyle: "none" | "blur" | "acrylic";
  blurPx: number;
  backgroundColor: string;
  textColor: string;
  borderColor: string;
  minWidthDip: number;
  preferredWidthDip: number;
  maxWidthDip: number;
  capsuleHeightDip: number;
  cornerRadiusPx: number;
  fontSizePx: number;
  spectrumWidthPx: number;
  spectrumBars: number;
  spectrumStyle: "bars" | "equalizer" | "wave" | "mirror-wave" | "dots";
  showSpectrum: boolean;
  showMediaControls: boolean;
  animateLyrics: boolean;
  opacityPercent: number;
  accentColor: string;
  activeMode: string;
  theme: "m3-dark" | "m3-light" | "waybar-dark" | "waybar-light";
  hideOnFullscreen: boolean;
  maxClipboardItems: number;
  autostart: boolean;
}

interface BootstrapPayload {
  settings: AppSettings;
}

const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const autoWidthEl = el<HTMLInputElement>("inp-auto-width");
const autoCompactEl = el<HTMLInputElement>("inp-auto-compact");
const compactWidthEl = el<HTMLInputElement>("inp-compact-width");
const animStyleEl = el<HTMLSelectElement>("inp-anim-style");
const lyricAnimStyleEl = el<HTMLSelectElement>("inp-lyric-anim-style");
const blurStyleEl = el<HTMLSelectElement>("inp-blur-style");
const blurPxEl = el<HTMLInputElement>("inp-blur-px");
const bgColorEl = el<HTMLInputElement>("inp-bg-color");
const textColorEl = el<HTMLInputElement>("inp-text-color");
const borderColorEl = el<HTMLInputElement>("inp-border-color");
const btnBgAuto = el<HTMLButtonElement>("btn-bg-auto");
const btnTextAuto = el<HTMLButtonElement>("btn-text-auto");
const btnBorderAuto = el<HTMLButtonElement>("btn-border-auto");
const prefWidthEl = el<HTMLInputElement>("inp-pref-width");
const heightEl = el<HTMLInputElement>("inp-height");
const radiusEl = el<HTMLInputElement>("inp-radius");
const fontSizeEl = el<HTMLInputElement>("inp-font-size");
const specWidthEl = el<HTMLInputElement>("inp-spec-width");
const specBarsEl = el<HTMLInputElement>("inp-spec-bars");
const specStyleEl = el<HTMLSelectElement>("inp-spec-style");
const showSpecEl = el<HTMLInputElement>("inp-show-spec");
const showMediaEl = el<HTMLInputElement>("inp-show-media");
const animLyricsEl = el<HTMLInputElement>("inp-anim-lyrics");
const themeEl = el<HTMLSelectElement>("inp-theme");
const accentEl = el<HTMLInputElement>("inp-accent");
const opacityEl = el<HTMLInputElement>("inp-opacity");
const fullscreenEl = el<HTMLInputElement>("inp-fullscreen");
const clipMaxEl = el<HTMLInputElement>("inp-clip-max");
const autostartEl = el<HTMLInputElement>("inp-autostart");
const statusEl = el<HTMLElement>("save-status");
const resetBtn = el<HTMLButtonElement>("btn-reset");

const rowPrefWidth = el<HTMLElement>("row-pref-width");
const rowCompactWidth = el<HTMLElement>("row-compact-width");
const rowBlurPx = el<HTMLElement>("row-blur-px");
const rowLyricAnimStyle = el<HTMLElement>("row-lyric-anim-style");

const accentSwatches = Array.from(document.querySelectorAll<HTMLButtonElement>(".color-swatch[data-color]"));
const bgSwatches = Array.from(document.querySelectorAll<HTMLButtonElement>(".bg-swatch"));

let customBgHex = "";
let customTextHex = "";
let customBorderHex = "";

let saveTimer: number | undefined;

function normalizeTheme(theme: string): "m3-dark" | "m3-light" {
  return theme === "m3-light" || theme === "waybar-light" ? "m3-light" : "m3-dark";
}

function mixHex(hexA: string, hexB: string, weightA: number): string {
  const rA = parseInt(hexA.slice(1, 3), 16);
  const gA = parseInt(hexA.slice(3, 5), 16);
  const bA = parseInt(hexA.slice(5, 7), 16);
  const rB = parseInt(hexB.slice(1, 3), 16);
  const gB = parseInt(hexB.slice(3, 5), 16);
  const bB = parseInt(hexB.slice(5, 7), 16);
  const w = Math.max(0, Math.min(1, weightA));
  const r = Math.round(rA * w + rB * (1 - w));
  const g = Math.round(gA * w + gB * (1 - w));
  const b = Math.round(bA * w + bB * (1 - w));
  return `#${r.toString(16).padStart(2, "0")}${g.toString(16).padStart(2, "0")}${b.toString(16).padStart(2, "0")}`;
}

function applyLocalAppearance(theme: string, accent: string, animStyle?: string): void {
  const root = document.documentElement;
  const cleanTheme = normalizeTheme(theme);
  const isLight = cleanTheme === "m3-light";
  root.setAttribute("data-theme", cleanTheme);
  if (animStyle) {
    root.setAttribute("data-anim", animStyle);
  }
  if (/^#[0-9a-fA-F]{6}$/.test(accent)) {
    const r = parseInt(accent.slice(1, 3), 16);
    const g = parseInt(accent.slice(3, 5), 16);
    const b = parseInt(accent.slice(5, 7), 16);
    const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
    root.style.setProperty("--md-sys-color-primary", accent);
    root.style.setProperty("--md-sys-color-on-primary", lum > 0.56 ? "#09131f" : "#ffffff");
    root.style.setProperty(
      "--md-sys-color-secondary-container",
      mixHex(accent, isLight ? "#ffffff" : "#1a1e26", 0.28)
    );
    root.style.setProperty(
      "--md-sys-color-on-secondary-container",
      mixHex(accent, isLight ? "#0c1420" : "#ffffff", isLight ? 0.42 : 0.72)
    );
  }
  for (const sw of accentSwatches) {
    sw.setAttribute(
      "aria-pressed",
      String((sw.dataset.color || "").toLowerCase() === accent.toLowerCase())
    );
  }
  for (const sw of bgSwatches) {
    sw.setAttribute(
      "aria-pressed",
      String(customBgHex !== "" && (sw.dataset.bg || "").toLowerCase() === customBgHex.toLowerCase())
    );
  }
}

function syncReadouts(): void {
  const isAuto = autoWidthEl.checked;
  rowPrefWidth.hidden = isAuto;
  rowCompactWidth.hidden = !autoCompactEl.checked;
  rowBlurPx.hidden = blurStyleEl.value === "none";
  rowLyricAnimStyle.hidden = !animLyricsEl.checked;

  el("val-pref-width").textContent = `${prefWidthEl.value} px`;
  el("val-compact-width").textContent = `${compactWidthEl.value} px`;
  el("val-blur-px").textContent = `${blurPxEl.value} px`;
  el("val-height").textContent = `${heightEl.value} px`;
  const r = Number(radiusEl.value);
  el("val-radius").textContent = r >= 20 ? "Pill" : `${r} px`;
  el("val-font-size").textContent = `${fontSizeEl.value} px`;
  el("val-spec-width").textContent = `${specWidthEl.value} px`;
  el("val-spec-bars").textContent = `${specBarsEl.value} bar`;
  el("val-opacity").textContent = `${opacityEl.value}%`;
}

function populateFromSettings(s: AppSettings): void {
  autoWidthEl.checked = s.autoWidth;
  autoCompactEl.checked = s.autoCompactIdle ?? true;
  compactWidthEl.value = String(s.compactWidthDip ?? 196);
  animStyleEl.value = s.animationStyle || "smooth-bounce";
  lyricAnimStyleEl.value = s.lyricAnimationStyle || "expressive";
  blurStyleEl.value = s.blurStyle || "none";
  blurPxEl.value = String(s.blurPx ?? 12);
  customBgHex = s.backgroundColor || "";
  customTextHex = s.textColor || "";
  customBorderHex = s.borderColor || "";
  const isLight = normalizeTheme(s.theme) === "m3-light";
  bgColorEl.value = customBgHex || (isLight ? "#f4f6fa" : "#101318");
  textColorEl.value = customTextHex || (isLight ? "#181c22" : "#e4e7ee");
  borderColorEl.value = customBorderHex || (isLight ? "#c3cbd9" : "#363d4b");
  prefWidthEl.value = String(s.preferredWidthDip);
  heightEl.value = String(s.capsuleHeightDip);
  radiusEl.value = String(s.cornerRadiusPx);
  fontSizeEl.value = String(s.fontSizePx);
  specWidthEl.value = String(s.spectrumWidthPx);
  specBarsEl.value = String(s.spectrumBars);
  specStyleEl.value = s.spectrumStyle || "bars";
  showSpecEl.checked = s.showSpectrum;
  showMediaEl.checked = s.showMediaControls;
  animLyricsEl.checked = s.animateLyrics;
  themeEl.value = normalizeTheme(s.theme);
  accentEl.value = s.accentColor || "#8ec5ff";
  opacityEl.value = String(s.opacityPercent);
  fullscreenEl.checked = s.hideOnFullscreen;
  clipMaxEl.value = String(s.maxClipboardItems);
  autostartEl.checked = s.autostart;

  applyLocalAppearance(themeEl.value, accentEl.value, animStyleEl.value);
  syncReadouts();
}

function scheduleSave(): void {
  const prefW = Math.min(1200, Math.max(220, Number(prefWidthEl.value) || 440));
  const compactW = Math.min(320, Math.max(150, Number(compactWidthEl.value) || 196));
  const maxClip = Math.min(80, Math.max(5, Number(clipMaxEl.value) || 25));

  applyLocalAppearance(themeEl.value, accentEl.value, animStyleEl.value);
  syncReadouts();

  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer);
  }
  saveTimer = window.setTimeout(() => {
    void invoke<AppSettings>("update_settings", {
      patch: {
        autoWidth: autoWidthEl.checked,
        autoCompactIdle: autoCompactEl.checked,
        compactWidthDip: compactW,
        animationStyle: animStyleEl.value || "smooth-bounce",
        lyricAnimationStyle: lyricAnimStyleEl.value || "expressive",
        blurStyle: blurStyleEl.value || "none",
        blurPx: Number(blurPxEl.value) || 12,
        backgroundColor: customBgHex,
        textColor: customTextHex,
        borderColor: customBorderHex,
        minWidthDip: 220,
        preferredWidthDip: prefW,
        maxWidthDip: 1400,
        capsuleHeightDip: Number(heightEl.value) || 36,
        cornerRadiusPx: Number(radiusEl.value) || 20,
        fontSizePx: Number(fontSizeEl.value) || 12,
        spectrumWidthPx: Number(specWidthEl.value) || 64,
        spectrumBars: Number(specBarsEl.value) || 16,
        spectrumStyle: specStyleEl.value || "bars",
        showSpectrum: showSpecEl.checked,
        showMediaControls: showMediaEl.checked,
        animateLyrics: animLyricsEl.checked,
        opacityPercent: Number(opacityEl.value) || 98,
        accentColor: accentEl.value || "#8ec5ff",
        theme: themeEl.value,
        hideOnFullscreen: fullscreenEl.checked,
        maxClipboardItems: maxClip,
        autostart: autostartEl.checked,
      },
    })
      .then((updated) => {
        applyLocalAppearance(updated.theme, updated.accentColor, updated.animationStyle);
        statusEl.textContent = "Pengaturan disimpan";
      })
      .catch((err) => {
        statusEl.textContent = `Gagal menyimpan: ${String(err)}`;
      });
  }, 90);
}

async function initSettings(): Promise<void> {
  populateFromSettings({
    autoWidth: true,
    autoCompactIdle: true,
    compactWidthDip: 196,
    animationStyle: "smooth-bounce",
    lyricAnimationStyle: "expressive",
    blurStyle: "none",
    blurPx: 12,
    backgroundColor: "",
    textColor: "",
    borderColor: "",
    minWidthDip: 240,
    preferredWidthDip: 440,
    maxWidthDip: 620,
    capsuleHeightDip: 36,
    cornerRadiusPx: 20,
    fontSizePx: 12,
    spectrumWidthPx: 64,
    spectrumBars: 16,
    spectrumStyle: "bars",
    showSpectrum: true,
    showMediaControls: true,
    animateLyrics: true,
    opacityPercent: 98,
    accentColor: "#8ec5ff",
    activeMode: "music",
    theme: "m3-dark",
    hideOnFullscreen: true,
    maxClipboardItems: 25,
    autostart: false,
  });

  const liveInputs = [
    prefWidthEl,
    compactWidthEl,
    blurPxEl,
    heightEl,
    radiusEl,
    fontSizeEl,
    specWidthEl,
    specBarsEl,
    opacityEl,
    accentEl,
  ];
  for (const inp of liveInputs) {
    inp.addEventListener("input", scheduleSave);
  }

  bgColorEl.addEventListener("input", () => {
    customBgHex = bgColorEl.value;
    scheduleSave();
  });
  textColorEl.addEventListener("input", () => {
    customTextHex = textColorEl.value;
    scheduleSave();
  });
  borderColorEl.addEventListener("input", () => {
    customBorderHex = borderColorEl.value;
    scheduleSave();
  });

  btnBgAuto.addEventListener("click", () => {
    customBgHex = "";
    bgColorEl.value = normalizeTheme(themeEl.value) === "m3-light" ? "#f4f6fa" : "#101318";
    scheduleSave();
  });
  btnTextAuto.addEventListener("click", () => {
    customTextHex = "";
    textColorEl.value = normalizeTheme(themeEl.value) === "m3-light" ? "#181c22" : "#e4e7ee";
    scheduleSave();
  });
  btnBorderAuto.addEventListener("click", () => {
    customBorderHex = "";
    borderColorEl.value = normalizeTheme(themeEl.value) === "m3-light" ? "#c3cbd9" : "#363d4b";
    scheduleSave();
  });

  const changeInputs = [
    autoWidthEl,
    autoCompactEl,
    animStyleEl,
    lyricAnimStyleEl,
    blurStyleEl,
    specStyleEl,
    showSpecEl,
    showMediaEl,
    animLyricsEl,
    themeEl,
    fullscreenEl,
    clipMaxEl,
    autostartEl,
  ];
  for (const inp of changeInputs) {
    inp.addEventListener("change", scheduleSave);
  }

  for (const sw of accentSwatches) {
    sw.addEventListener("click", () => {
      if (sw.dataset.color) {
        accentEl.value = sw.dataset.color;
        scheduleSave();
      }
    });
  }

  for (const sw of bgSwatches) {
    sw.addEventListener("click", () => {
      if (sw.dataset.bg) {
        customBgHex = sw.dataset.bg;
        bgColorEl.value = sw.dataset.bg;
        scheduleSave();
      }
    });
  }

  resetBtn.addEventListener("click", () => {
    void invoke<AppSettings>("reset_settings")
      .then((res) => {
        populateFromSettings(res);
        statusEl.textContent = "Direset ke default";
      })
      .catch((err) => {
        statusEl.textContent = `Gagal reset: ${String(err)}`;
      });
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      void getCurrentWindow().close();
    }
  });

  try {
    const boot = await invoke<BootstrapPayload>("get_bootstrap_state");
    populateFromSettings(boot.settings);
  } catch {
    statusEl.textContent = "Mode pratinjau";
  }
}

void initSettings();
