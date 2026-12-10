import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

type BarMode = "music" | "shelf" | "utility";

interface ShelfItem {
  id: string;
  name: string;
  path: string;
  extension: string;
  sizeBytes: number;
  isDir: boolean;
  permanent: boolean;
  addedAtMs: number;
  exists: boolean;
}

interface ClipboardEntry {
  id: string;
  kind: "text" | "image" | "screenshot";
  preview: string;
  textValue?: string | null;
  imagePath?: string | null;
  createdAtMs: number;
}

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
  activeMode: BarMode;
  theme: "m3-dark" | "m3-light" | "waybar-dark" | "waybar-light";
  hideOnFullscreen: boolean;
  maxClipboardItems: number;
  autostart: boolean;
  permanentShelf: ShelfItem[];
}

interface BootstrapPayload {
  settings: AppSettings;
  temporaryShelf: ShelfItem[];
  permanentShelf: ShelfItem[];
  clipboardItems: ClipboardEntry[];
}

interface ShelfStatePayload {
  temporaryShelf: ShelfItem[];
  permanentShelf: ShelfItem[];
}

interface MediaUiPayload {
  hasSession: boolean;
  isPlaying: boolean;
  title: string;
  artist: string;
  lyricLine: string;
  lyricStatus: string;
}

const MODES: BarMode[] = ["music", "shelf", "utility"];

let currentSettings: AppSettings = {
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
  permanentShelf: [],
};

let activeMode: BarMode = "music";
let isMediaPlaying = false;
let isAudioActive = false;
let audioIdleTimer: number | undefined;
let shelfTab: "temp" | "perm" = "temp";
let temporaryShelf: ShelfItem[] = [];
let permanentShelf: ShelfItem[] = [];
let clipboardItems: ClipboardEntry[] = [];
let toastTimer: number | undefined;
const reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");

const shellEl = document.getElementById("waybar-shell") as HTMLElement;
const tablistEl = document.getElementById("mode-tablist") as HTMLElement;
const tabButtons = Array.from(
  tablistEl.querySelectorAll<HTMLButtonElement>('[role="tab"]')
);
const panels: Record<BarMode, HTMLElement> = {
  music: document.getElementById("panel-music") as HTMLElement,
  shelf: document.getElementById("panel-shelf") as HTMLElement,
  utility: document.getElementById("panel-utility") as HTMLElement,
};

const spectrumWrapEl = document.querySelector(".m3-spectrum-wrap") as HTMLElement;
const spectrumCanvas = document.getElementById("spectrum-canvas") as HTMLCanvasElement;
const spectrumCtx = spectrumCanvas.getContext("2d");
const transportGroupEl = document.querySelector(".transport-group") as HTMLElement;
const lyricTextEl = document.getElementById("lyric-text") as HTMLElement;
const lyricViewportEl = document.getElementById("lyric-viewport") as HTMLElement;
const playIconSvg = document.getElementById("icon-play-svg") as unknown as SVGElement;

const shelfCountBadge = document.getElementById("shelf-count-badge") as HTMLElement;
const countTempEl = document.getElementById("count-temp") as HTMLElement;
const countPermEl = document.getElementById("count-perm") as HTMLElement;
const btnShelfTemp = document.getElementById("btn-shelf-temp") as HTMLButtonElement;
const btnShelfPerm = document.getElementById("btn-shelf-perm") as HTMLButtonElement;
const shelfScroller = document.getElementById("shelf-scroller") as HTMLElement;
const btnClearTemp = document.getElementById("btn-clear-temp") as HTMLButtonElement;

const clipboardScroller = document.getElementById("clipboard-scroller") as HTMLElement;
const btnClearClip = document.getElementById("btn-clear-clip") as HTMLButtonElement;
const dropBanner = document.getElementById("drop-banner") as HTMLElement;
const toastEl = document.getElementById("inline-toast") as HTMLElement;
const srStatusEl = document.getElementById("sr-status") as HTMLElement;

function announce(message: string, showVisualToast = true): void {
  srStatusEl.textContent = message;
  if (!showVisualToast) return;
  toastEl.textContent = message;
  toastEl.hidden = false;
  if (toastTimer !== undefined) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(() => {
    toastEl.hidden = true;
  }, 1500);
}

function isMotionEnabled(): boolean {
  return currentSettings.animationStyle !== "minimal" && !reducedMotionQuery.matches;
}

function syncCompactState(): void {
  const shouldCompact =
    (currentSettings.autoCompactIdle ?? true) &&
    activeMode === "music" &&
    !isMediaPlaying &&
    !isAudioActive;
  shellEl.classList.toggle("is-compact", shouldCompact);
}

function hexToRgba(hex: string, alpha: number): string {
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(2)})`;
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

function applyAccentTokens(root: HTMLElement, accentHex: string, isLight: boolean): void {
  const r = parseInt(accentHex.slice(1, 3), 16);
  const g = parseInt(accentHex.slice(3, 5), 16);
  const b = parseInt(accentHex.slice(5, 7), 16);
  const luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255;

  root.style.setProperty("--md-sys-color-primary", accentHex);
  root.style.setProperty("--md-sys-color-on-primary", luminance > 0.56 ? "#09131f" : "#ffffff");
  if (isLight) {
    root.style.setProperty("--md-sys-color-secondary-container", mixHex(accentHex, "#ffffff", 0.28));
    root.style.setProperty(
      "--md-sys-color-on-secondary-container",
      mixHex(accentHex, "#0c1420", 0.42)
    );
  } else {
    root.style.setProperty("--md-sys-color-secondary-container", mixHex(accentHex, "#1a1e26", 0.28));
    root.style.setProperty(
      "--md-sys-color-on-secondary-container",
      mixHex(accentHex, "#ffffff", 0.72)
    );
  }
  root.style.setProperty("--md-state-hover", hexToRgba(accentHex, isLight ? 0.12 : 0.14));
  root.style.setProperty("--md-state-pressed", hexToRgba(accentHex, isLight ? 0.2 : 0.22));
}

function isLyricMotionEnabled(): boolean {
  return (
    currentSettings.animateLyrics &&
    currentSettings.lyricAnimationStyle !== "none" &&
    isMotionEnabled()
  );
}

function applySettingsToUi(s: AppSettings): void {
  currentSettings = s;
  const cleanTheme =
    s.theme === "m3-light" || s.theme === "waybar-light" ? "m3-light" : "m3-dark";
  const root = document.documentElement;
  root.setAttribute("data-theme", cleanTheme);
  root.setAttribute("data-anim", s.animationStyle || "smooth-bounce");
  root.setAttribute("data-lyric-anim", s.lyricAnimationStyle || "expressive");
  root.setAttribute("data-blur", s.blurStyle || "none");

  const radiusCss = s.cornerRadiusPx >= 20 ? "9999px" : `${s.cornerRadiusPx}px`;
  root.style.setProperty("--capsule-radius", radiusCss);
  root.style.setProperty("--capsule-font-size", `${s.fontSizePx}px`);
  root.style.setProperty("--capsule-opacity", (s.opacityPercent / 100).toFixed(2));
  root.style.setProperty("--capsule-blur-px", `${Math.max(0, Math.min(24, s.blurPx ?? 12))}px`);

  if (s.accentColor && /^#[0-9a-fA-F]{6}$/.test(s.accentColor)) {
    applyAccentTokens(root, s.accentColor, cleanTheme === "m3-light");
  }

  const baseBgHex =
    s.backgroundColor && /^#[0-9a-fA-F]{6}$/.test(s.backgroundColor)
      ? s.backgroundColor
      : cleanTheme === "m3-light"
        ? "#f4f6fa"
        : "#101318";

  if (s.blurStyle && s.blurStyle !== "none") {
    const glassAlpha = Math.max(0.35, Math.min(0.86, (s.opacityPercent / 100) * 0.72));
    root.style.setProperty("--capsule-bg", hexToRgba(baseBgHex, glassAlpha));
  } else if (s.backgroundColor && /^#[0-9a-fA-F]{6}$/.test(s.backgroundColor)) {
    root.style.setProperty("--capsule-bg", s.backgroundColor);
  } else {
    root.style.removeProperty("--capsule-bg");
  }

  if (s.textColor && /^#[0-9a-fA-F]{6}$/.test(s.textColor)) {
    root.style.setProperty("--capsule-text", s.textColor);
  } else {
    root.style.removeProperty("--capsule-text");
  }

  if (s.borderColor && /^#[0-9a-fA-F]{6}$/.test(s.borderColor)) {
    root.style.setProperty("--capsule-border", s.borderColor);
  } else {
    root.style.removeProperty("--capsule-border");
  }

  spectrumWrapEl.hidden = !s.showSpectrum;
  transportGroupEl.hidden = !s.showMediaControls;

  const specW = Math.max(36, Math.min(128, s.spectrumWidthPx || 64));
  if (spectrumCanvas.width !== specW) {
    spectrumCanvas.width = specW;
    spectrumCanvas.style.width = `${specW}px`;
  }

  drawSpectrumBars(lastSpectrumValues);
  syncCompactState();
  refreshLyricMarquee();
}

function selectMode(mode: BarMode, notifyBackend = true): void {
  const changed = activeMode !== mode;
  activeMode = mode;
  for (const tab of tabButtons) {
    const isSelected = tab.dataset.mode === mode;
    tab.setAttribute("aria-selected", String(isSelected));
    tab.toggleAttribute("focusgroupstart", isSelected);
    if (!("focusGroup" in HTMLElement.prototype)) {
      tab.tabIndex = isSelected ? 0 : -1;
    }
  }

  for (const key of MODES) {
    const panel = panels[key];
    if (key === mode) {
      panel.removeAttribute("hidden");
      if (changed && isMotionEnabled()) {
        panel.classList.remove("panel-enter");
        void panel.offsetWidth;
        panel.classList.add("panel-enter");
      }
    } else {
      panel.classList.remove("panel-enter");
      panel.setAttribute("hidden", "until-found");
    }
  }

  syncCompactState();

  if (notifyBackend) {
    void invoke("set_active_mode", { mode });
  }
}

function setupTablistAccessibility(): void {
  for (const tab of tabButtons) {
    tab.addEventListener("click", () => {
      const m = tab.dataset.mode as BarMode;
      selectMode(m, true);
    });
  }

  for (const key of MODES) {
    panels[key].addEventListener("beforematch", () => selectMode(key, true));
  }

  if (!("focusGroup" in HTMLElement.prototype)) {
    tabButtons.forEach((b) => {
      b.tabIndex = b.getAttribute("aria-selected") === "true" ? 0 : -1;
    });
    tablistEl.addEventListener("keydown", (e) => {
      const idx = tabButtons.indexOf(document.activeElement as HTMLButtonElement);
      if (idx < 0) return;
      let next = idx;
      if (e.key === "ArrowRight") next = (idx + 1) % tabButtons.length;
      else if (e.key === "ArrowLeft") next = (idx - 1 + tabButtons.length) % tabButtons.length;
      else if (e.key === "Home") next = 0;
      else if (e.key === "End") next = tabButtons.length - 1;
      else return;

      e.preventDefault();
      const target = tabButtons[next];
      target.focus();
      selectMode(target.dataset.mode as BarMode, true);
    });
  }

  tablistEl.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const dir = e.deltaY > 0 ? 1 : -1;
      const cur = MODES.indexOf(activeMode);
      const next = MODES[(cur + dir + MODES.length) % MODES.length];
      selectMode(next, true);
    },
    { passive: false }
  );
}

function bindHorizontalWheel(scroller: HTMLElement): void {
  scroller.addEventListener(
    "wheel",
    (e) => {
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        scroller.scrollLeft += e.deltaY * 0.85;
      }
    },
    { passive: false }
  );
}

// Real-time Canvas 2D Material Design 3 Spectrum Visualizer (5 Custom Styles)
let lastSpectrumValues: number[] = new Array<number>(16).fill(0);
let eqPeaks: number[] = new Array<number>(24).fill(0);

function resampleSpectrum(values: number[], count: number, reduceMotion: boolean): number[] {
  const out = new Array<number>(count);
  const srcMax = Math.max(1, values.length - 1);
  for (let i = 0; i < count; i++) {
    const srcIdx = (i / Math.max(1, count - 1)) * srcMax;
    const lo = Math.floor(srcIdx);
    const hi = Math.min(values.length - 1, Math.ceil(srcIdx));
    const frac = srcIdx - lo;
    const interp = (values[lo] ?? 0) * (1 - frac) + (values[hi] ?? 0) * frac;
    const raw = Math.max(0, Math.min(1, interp / 255));
    out[i] = reduceMotion ? Math.round(raw * 4) / 4 : raw;
  }
  return out;
}

function drawSpectrumBars(values: number[]): void {
  lastSpectrumValues = values;
  if (!spectrumCtx || !currentSettings.showSpectrum) return;

  const w = spectrumCanvas.width;
  const h = spectrumCanvas.height;
  spectrumCtx.clearRect(0, 0, w, h);

  const styles = getComputedStyle(document.documentElement);
  const accent = styles.getPropertyValue("--md-sys-color-primary").trim() || "#8ec5ff";
  const muted = styles.getPropertyValue("--md-sys-color-outline-variant").trim() || "#363d4b";

  const count = Math.max(8, Math.min(24, currentSettings.spectrumBars || 16));
  const style = currentSettings.spectrumStyle || "bars";
  const samples = resampleSpectrum(values.length ? values : [0, 0], count, reducedMotionQuery.matches);

  if (style === "wave" || style === "mirror-wave") {
    const padX = 3;
    const usableW = Math.max(10, w - padX * 2);
    const midY = h / 2;
    const baseBottom = h - 2;
    const anyActive = samples.some((v) => v > 0.03);

    if (style === "wave") {
      const pts = samples.map((v, i) => ({
        x: padX + (i / Math.max(1, count - 1)) * usableW,
        y: baseBottom - Math.max(1.5, v * (h - 4)),
      }));

      spectrumCtx.beginPath();
      spectrumCtx.moveTo(pts[0].x, baseBottom);
      spectrumCtx.lineTo(pts[0].x, pts[0].y);
      for (let i = 0; i < pts.length - 1; i++) {
        const cx = (pts[i].x + pts[i + 1].x) / 2;
        const cy = (pts[i].y + pts[i + 1].y) / 2;
        spectrumCtx.quadraticCurveTo(pts[i].x, pts[i].y, cx, cy);
      }
      const last = pts[pts.length - 1];
      spectrumCtx.lineTo(last.x, last.y);
      spectrumCtx.lineTo(last.x, baseBottom);
      spectrumCtx.closePath();
      spectrumCtx.fillStyle = anyActive && /^#[0-9a-fA-F]{6}$/.test(accent)
        ? hexToRgba(accent, 0.25)
        : "transparent";
      spectrumCtx.fill();

      spectrumCtx.beginPath();
      spectrumCtx.moveTo(pts[0].x, pts[0].y);
      for (let i = 0; i < pts.length - 1; i++) {
        const cx = (pts[i].x + pts[i + 1].x) / 2;
        const cy = (pts[i].y + pts[i + 1].y) / 2;
        spectrumCtx.quadraticCurveTo(pts[i].x, pts[i].y, cx, cy);
      }
      spectrumCtx.lineTo(last.x, last.y);
      spectrumCtx.strokeStyle = anyActive ? accent : muted;
      spectrumCtx.lineWidth = 1.7;
      spectrumCtx.lineCap = "round";
      spectrumCtx.stroke();
    } else {
      // mirror-wave (Symmetric Soundwave)
      const halfMax = (h - 4) / 2;
      const topPts = samples.map((v, i) => ({
        x: padX + (i / Math.max(1, count - 1)) * usableW,
        y: midY - Math.max(1, v * halfMax),
      }));
      const botPts = samples.map((v, i) => ({
        x: padX + (i / Math.max(1, count - 1)) * usableW,
        y: midY + Math.max(1, v * halfMax),
      }));

      spectrumCtx.beginPath();
      spectrumCtx.moveTo(topPts[0].x, topPts[0].y);
      for (let i = 0; i < topPts.length - 1; i++) {
        const cx = (topPts[i].x + topPts[i + 1].x) / 2;
        const cy = (topPts[i].y + topPts[i + 1].y) / 2;
        spectrumCtx.quadraticCurveTo(topPts[i].x, topPts[i].y, cx, cy);
      }
      const lastTop = topPts[topPts.length - 1];
      spectrumCtx.lineTo(lastTop.x, lastTop.y);

      for (let i = botPts.length - 1; i > 0; i--) {
        const cx = (botPts[i].x + botPts[i - 1].x) / 2;
        const cy = (botPts[i].y + botPts[i - 1].y) / 2;
        spectrumCtx.quadraticCurveTo(botPts[i].x, botPts[i].y, cx, cy);
      }
      spectrumCtx.lineTo(botPts[0].x, botPts[0].y);
      spectrumCtx.closePath();
      spectrumCtx.fillStyle = anyActive ? accent : muted;
      spectrumCtx.fill();
    }
    return;
  }

  const gap = count > 18 ? 1 : 2;
  const padX = 2;
  const barW = Math.max(2, Math.floor((w - padX * 2 - gap * (count - 1)) / count));
  const totalW = count * barW + (count - 1) * gap;
  const startX = Math.floor((w - totalW) / 2);
  const maxBarH = h - 4;

  for (let i = 0; i < count; i++) {
    const norm = samples[i];
    const x = startX + i * (barW + gap);

    if (style === "equalizer") {
      const barH = Math.max(2, Math.round(norm * (h - 5)));
      const y = h - 2 - barH;
      eqPeaks[i] = Math.max(norm, (eqPeaks[i] ?? 0) - 0.045);
      const peakY = Math.max(1, Math.round(h - 3 - eqPeaks[i] * (h - 5)));

      spectrumCtx.fillStyle = norm > 0.03 ? accent : muted;
      spectrumCtx.fillRect(x, y, barW, barH);
      if (eqPeaks[i] > 0.06) {
        spectrumCtx.fillRect(x, Math.min(peakY, y - 1), barW, 1.5);
      }
    } else if (style === "dots") {
      const midY = h / 2;
      const offset = Math.round(norm * ((h - 6) / 2));
      const r = Math.max(1.2, barW / 2);
      spectrumCtx.fillStyle = norm > 0.03 ? accent : muted;
      spectrumCtx.beginPath();
      spectrumCtx.arc(x + r, midY - offset, r, 0, Math.PI * 2);
      if (offset >= 2) {
        spectrumCtx.arc(x + r, midY + offset, r, 0, Math.PI * 2);
      }
      spectrumCtx.fill();
    } else {
      // Classic M3 centered rounded stadium bars
      const barH = Math.max(3, Math.round(norm * maxBarH));
      const y = Math.round((h - barH) / 2);
      spectrumCtx.fillStyle = norm > 0.03 ? accent : muted;
      spectrumCtx.beginPath();
      if (typeof spectrumCtx.roundRect === "function") {
        spectrumCtx.roundRect(x, y, barW, barH, 2);
      } else {
        spectrumCtx.rect(x, y, barW, barH);
      }
      spectrumCtx.fill();
    }
  }
}

let lastRenderedLyric = "";

function refreshLyricMarquee(): void {
  lyricViewportEl.classList.remove("is-scrolling");
  lyricTextEl.classList.remove("lyric-enter", "lyric-marquee");

  if (!isLyricMotionEnabled()) {
    lyricTextEl.style.removeProperty("--scroll-dist");
    lyricTextEl.style.removeProperty("--scroll-dur");
    return;
  }

  void lyricTextEl.offsetWidth;
  const overflowPx = lyricTextEl.scrollWidth - lyricViewportEl.clientWidth;
  if (overflowPx > 6) {
    const dist = -(overflowPx + 14);
    const durSec = Math.max(4.5, Math.min(13, overflowPx / 32));
    lyricTextEl.style.setProperty("--scroll-dist", `${dist}px`);
    lyricTextEl.style.setProperty("--scroll-dur", `${durSec.toFixed(2)}s`);
    lyricViewportEl.classList.add("is-scrolling");
    lyricTextEl.classList.add("lyric-marquee");
  } else {
    lyricTextEl.style.removeProperty("--scroll-dist");
    lyricTextEl.style.removeProperty("--scroll-dur");
    lyricTextEl.classList.add("lyric-enter");
  }
}

function setAnimatedLyric(text: string, muted: boolean): void {
  const prevText = lastRenderedLyric;
  const changed = text !== prevText;
  const prevMuted = lyricTextEl.classList.contains("is-muted");
  lastRenderedLyric = text;

  lyricTextEl.classList.toggle("is-muted", muted);
  if (!changed) return;

  // Clear any leftover outgoing ghost from rapid track skips
  lyricViewportEl.querySelectorAll(".lyric-ghost").forEach((n) => n.remove());

  if (prevText && isLyricMotionEnabled()) {
    const ghost = document.createElement("span");
    ghost.className = `lyric-ghost lyric-swipe-out${prevMuted ? " is-muted" : ""}`;
    ghost.setAttribute("aria-hidden", "true");
    ghost.textContent = prevText;
    lyricViewportEl.append(ghost);

    const removeGhost = () => ghost.remove();
    ghost.addEventListener("animationend", removeGhost, { once: true });
    window.setTimeout(removeGhost, 460);
  }

  lyricTextEl.textContent = text;
  refreshLyricMarquee();
}

function updateMediaUi(payload: MediaUiPayload): void {
  isMediaPlaying = payload.hasSession && payload.isPlaying;
  syncCompactState();

  if (!payload.hasSession) {
    setAnimatedLyric("Tidak ada musik", true);
    lyricViewportEl.title = "Putar musik di browser atau aplikasi untuk menampilkan lirik";
    setPlayPauseIcon(false);
    return;
  }

  const nextText = payload.lyricLine || `${payload.title} - ${payload.artist}`;
  setAnimatedLyric(nextText, !payload.isPlaying);
  const trackLabel = payload.artist
    ? `${payload.title} - ${payload.artist}`
    : payload.title;
  lyricViewportEl.title = `${trackLabel} (${payload.lyricStatus})`;
  setPlayPauseIcon(payload.isPlaying);
}

function setPlayPauseIcon(isPlaying: boolean): void {
  playIconSvg.innerHTML = isPlaying
    ? '<rect x="3.8" y="3.2" width="2.8" height="9.6" rx="0.8" fill="currentColor"/><rect x="9.4" y="3.2" width="2.8" height="9.6" rx="0.8" fill="currentColor"/>'
    : '<path d="M4.8 3.2 12.6 8l-7.8 4.8V3.2Z" fill="currentColor"/>';
}

// Leak-free native OLE DoDragDrop trigger
function attachNativeOutDrag(el: HTMLElement, getFilePath: () => string | null): void {
  el.addEventListener("pointerdown", (downEvent) => {
    if (downEvent.button !== 0) return;
    const path = getFilePath();
    if (!path) return;

    const startX = downEvent.clientX;
    const startY = downEvent.clientY;

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
    };

    const onMove = (moveEvent: PointerEvent) => {
      if (Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) < 5) {
        return;
      }
      cleanup();
      el.dataset.justDragged = "1";
      void invoke("start_file_drag", { paths: [path] }).finally(() => {
        window.setTimeout(() => {
          delete el.dataset.justDragged;
        }, 180);
      });
    };

    const onEnd = () => {
      cleanup();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd, { once: true });
    window.addEventListener("pointercancel", onEnd, { once: true });
  });
}

function renderShelf(): void {
  const totalCount = temporaryShelf.length + permanentShelf.length;
  shelfCountBadge.textContent = String(totalCount);
  shelfCountBadge.hidden = totalCount === 0;
  countTempEl.textContent = String(temporaryShelf.length);
  countPermEl.textContent = String(permanentShelf.length);

  btnShelfTemp.setAttribute("aria-pressed", String(shelfTab === "temp"));
  btnShelfPerm.setAttribute("aria-pressed", String(shelfTab === "perm"));
  btnClearTemp.hidden = !(shelfTab === "temp" && temporaryShelf.length > 0);

  const items = shelfTab === "temp" ? temporaryShelf : permanentShelf;
  shelfScroller.replaceChildren();

  if (items.length === 0) {
    const empty = document.createElement("button");
    empty.type = "button";
    empty.className = "empty-hint empty-hint-btn";
    empty.textContent =
      shelfTab === "temp" ? "Tarik file atau klik + pilih" : "Pin file atau klik + pilih";
    empty.title = "Klik untuk memilih file dari komputer, atau tarik file langsung ke kapsul";
    empty.addEventListener("click", () => {
      document.getElementById("btn-shelf-add")?.click();
    });
    shelfScroller.append(empty);
    return;
  }

  for (const item of items) {
    const chip = document.createElement("div");
    chip.className = `item-chip${item.exists ? "" : " is-missing"}`;

    const mainBtn = document.createElement("button");
    mainBtn.type = "button";
    mainBtn.className = "chip-main-btn";
    mainBtn.setAttribute("aria-label", `Buka ${item.name}`);
    mainBtn.title = item.exists
      ? `${item.name}\nKlik: Buka | Tarik keluar: Drop ke aplikasi lain`
      : `${item.name} (File asal tidak ditemukan)`;

    if (item.extension) {
      const tag = document.createElement("span");
      tag.className = "chip-tag";
      tag.textContent = item.extension.slice(0, 4);
      mainBtn.append(tag);
    }

    const lbl = document.createElement("span");
    lbl.className = "chip-label";
    lbl.textContent = item.name;
    mainBtn.append(lbl);

    mainBtn.addEventListener("click", () => {
      if (mainBtn.dataset.justDragged === "1") return;
      void invoke("shelf_open_item", { path: item.path }).catch((err) => {
        announce(String(err));
      });
    });

    if (item.exists) {
      attachNativeOutDrag(mainBtn, () => item.path);
    }

    const pinBtn = document.createElement("button");
    pinBtn.type = "button";
    pinBtn.className = `chip-mini-btn${item.permanent ? " is-pinned" : ""}`;
    pinBtn.setAttribute(
      "aria-label",
      item.permanent ? `Ubah ${item.name} ke sementara` : `Pin ${item.name} jadi permanen`
    );
    pinBtn.title = item.permanent
      ? "Permanen (Klik untuk pindah ke Sementara)"
      : "Sementara (Klik untuk Pin Permanen)";
    pinBtn.innerHTML =
      '<svg aria-hidden="true" viewBox="0 0 16 16" width="10" height="10"><path d="M5 2.5h6l-.8 4.2 1.8 1.8v1H4v-1l1.8-1.8L5 2.5ZM8 9.5v4.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    pinBtn.addEventListener("click", () => {
      void invoke<ShelfStatePayload>("shelf_toggle_pin", { id: item.id }).then((res) => {
        temporaryShelf = res.temporaryShelf;
        permanentShelf = res.permanentShelf;
        renderShelf();
        announce(item.permanent ? "Dipindah ke Sementara" : "Dipin Permanen");
      });
    });

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "chip-mini-btn danger-hover";
    delBtn.setAttribute("aria-label", `Hapus ${item.name} dari rak`);
    delBtn.title = "Keluarkan dari rak (file asli aman)";
    delBtn.textContent = "×";
    delBtn.addEventListener("click", () => {
      void invoke<ShelfStatePayload>("shelf_remove_item", { id: item.id }).then((res) => {
        temporaryShelf = res.temporaryShelf;
        permanentShelf = res.permanentShelf;
        renderShelf();
      });
    });

    chip.append(mainBtn, pinBtn, delBtn);
    shelfScroller.append(chip);
  }
}

function renderClipboard(): void {
  clipboardScroller.replaceChildren();
  btnClearClip.hidden = clipboardItems.length === 0;

  if (clipboardItems.length === 0) {
    const empty = document.createElement("button");
    empty.type = "button";
    empty.className = "empty-hint empty-hint-btn";
    empty.textContent = "Salin teks atau klik Snip";
    empty.title = "Klik untuk mulai Snip area layar";
    empty.addEventListener("click", () => {
      document.getElementById("btn-snip")?.click();
    });
    clipboardScroller.append(empty);
    return;
  }

  for (const entry of clipboardItems) {
    const chip = document.createElement("div");
    chip.className = "item-chip";

    const mainBtn = document.createElement("button");
    mainBtn.type = "button";
    mainBtn.className = "chip-main-btn";
    mainBtn.setAttribute("aria-label", `Salin ulang ${entry.preview}`);

    const tag = document.createElement("span");
    tag.className = "chip-tag";
    tag.textContent =
      entry.kind === "screenshot" ? "SHOT" : entry.kind === "image" ? "IMG" : "TXT";

    const lbl = document.createElement("span");
    lbl.className = "chip-label";
    lbl.textContent = entry.preview;

    mainBtn.title = entry.imagePath
      ? `${entry.preview}\nKlik: Copy ke Clipboard | Tarik keluar: Drop file PNG`
      : `${entry.preview}\nKlik: Copy teks ke Clipboard`;

    mainBtn.append(tag, lbl);
    mainBtn.addEventListener("click", () => {
      if (mainBtn.dataset.justDragged === "1") return;
      void invoke("clipboard_activate_item", { id: entry.id })
        .then(() => announce("Tersalin ke Clipboard"))
        .catch(() => announce("Gagal menyalin"));
    });

    if (entry.imagePath) {
      const path = entry.imagePath;
      attachNativeOutDrag(mainBtn, () => path);
    }

    chip.append(mainBtn);

    if (entry.imagePath) {
      const pinBtn = document.createElement("button");
      pinBtn.type = "button";
      pinBtn.className = "chip-mini-btn";
      pinBtn.setAttribute("aria-label", `Simpan ${entry.preview} ke Rak Permanen`);
      pinBtn.title = "Simpan ke Rak File Permanen";
      pinBtn.innerHTML =
        '<svg aria-hidden="true" viewBox="0 0 16 16" width="10" height="10"><path d="M5 2.5h6l-.8 4.2 1.8 1.8v1H4v-1l1.8-1.8L5 2.5ZM8 9.5v4.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
      pinBtn.addEventListener("click", () => {
        void invoke<ShelfStatePayload>("clipboard_pin_to_shelf", { id: entry.id }).then(
          (res) => {
            temporaryShelf = res.temporaryShelf;
            permanentShelf = res.permanentShelf;
            renderShelf();
            announce("Disimpan ke Rak Permanen");
          }
        );
      });
      chip.append(pinBtn);
    }

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "chip-mini-btn danger-hover";
    delBtn.setAttribute("aria-label", `Hapus ${entry.preview}`);
    delBtn.title = "Hapus dari riwayat";
    delBtn.textContent = "×";
    delBtn.addEventListener("click", () => {
      void invoke<ClipboardEntry[]>("clipboard_remove_item", { id: entry.id }).then((list) => {
        clipboardItems = list;
        renderClipboard();
      });
    });

    chip.append(delBtn);
    clipboardScroller.append(chip);
  }
}

function triggerOpenSettings(): void {
  void invoke("open_settings_window").catch((err) => {
    announce(`Pengaturan gagal: ${String(err)}`);
  });
}

async function init(): Promise<void> {
  setupTablistAccessibility();
  bindHorizontalWheel(shelfScroller);
  bindHorizontalWheel(clipboardScroller);
  drawSpectrumBars(lastSpectrumValues);

  // Music transport buttons
  document.getElementById("btn-prev")?.addEventListener("click", () => {
    void invoke("media_control", { action: "prev" });
  });
  document.getElementById("btn-play")?.addEventListener("click", () => {
    void invoke("media_control", { action: "play_pause" });
  });
  document.getElementById("btn-next")?.addEventListener("click", () => {
    void invoke("media_control", { action: "next" });
  });

  // Shelf sub-tabs, native file picker +, & clear
  btnShelfTemp.addEventListener("click", () => {
    shelfTab = "temp";
    void invoke("set_shelf_tab", { permanent: false });
    renderShelf();
  });
  btnShelfPerm.addEventListener("click", () => {
    shelfTab = "perm";
    void invoke("set_shelf_tab", { permanent: true });
    renderShelf();
  });
  document.getElementById("btn-shelf-add")?.addEventListener("click", () => {
    const isPerm = shelfTab === "perm";
    void invoke<ShelfStatePayload>("shelf_pick_files", { permanent: isPerm })
      .then((res) => {
        temporaryShelf = res.temporaryShelf;
        permanentShelf = res.permanentShelf;
        renderShelf();
      })
      .catch((err) => announce(String(err)));
  });
  btnClearTemp.addEventListener("click", () => {
    void invoke<ShelfStatePayload>("shelf_clear_temporary").then((res) => {
      temporaryShelf = res.temporaryShelf;
      permanentShelf = res.permanentShelf;
      renderShelf();
      announce("Rak sementara dibersihkan");
    });
  });

  // Utility capture & clear
  document.getElementById("btn-snip")?.addEventListener("click", () => {
    void invoke("open_snip_overlay").catch((err) => announce(`Snip gagal: ${String(err)}`));
  });
  document.getElementById("btn-fullshot")?.addEventListener("click", () => {
    void invoke("take_fullscreen_screenshot")
      .then(() => announce("Screenshot tersalin"))
      .catch((err) => announce(String(err)));
  });
  btnClearClip.addEventListener("click", () => {
    void invoke<ClipboardEntry[]>("clipboard_clear_all").then((list) => {
      clipboardItems = list;
      renderClipboard();
      announce("Riwayat clipboard dibersihkan");
    });
  });

  // Settings window trigger (gear button + right-click context action)
  document.getElementById("btn-settings")?.addEventListener("click", triggerOpenSettings);
  shellEl.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    triggerOpenSettings();
  });

  window.addEventListener("resize", () => {
    refreshLyricMarquee();
  });

  // Native Tauri Drag-Drop Listener (auto-switches to File Shelf when dragging files over bar)
  try {
    await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "enter" || event.payload.type === "over") {
        if (activeMode !== "shelf") {
          selectMode("shelf", true);
        }
        shellEl.classList.add("drag-active");
        dropBanner.textContent =
          shelfTab === "perm"
            ? "Lepas file ke Rak Permanen"
            : "Lepas file ke Rak Sementara";
        dropBanner.hidden = false;
      } else if (event.payload.type === "leave") {
        shellEl.classList.remove("drag-active");
        dropBanner.hidden = true;
      } else if (event.payload.type === "drop") {
        shellEl.classList.remove("drag-active");
        dropBanner.hidden = true;
        const paths = event.payload.paths;
        if (paths && paths.length > 0) {
          const isPerm = shelfTab === "perm";
          void invoke<ShelfStatePayload>("shelf_add_paths", {
            paths,
            permanent: isPerm,
          }).then((res) => {
            temporaryShelf = res.temporaryShelf;
            permanentShelf = res.permanentShelf;
            renderShelf();
            announce(
              isPerm
                ? `${paths.length} file disimpan Permanen`
                : `${paths.length} file masuk Rak Sementara`
            );
          });
        }
      }
    });
  } catch {
    // Graceful fallback outside Tauri webview
  }

  // Backend event subscriptions
  await listen<number[]>("spectrum-frame", (ev) => {
    const vals = Array.isArray(ev.payload) ? ev.payload : [];
    const hasEnergy = vals.some((v) => v > 6);
    if (hasEnergy) {
      if (audioIdleTimer !== undefined) {
        window.clearTimeout(audioIdleTimer);
        audioIdleTimer = undefined;
      }
      if (!isAudioActive) {
        isAudioActive = true;
        syncCompactState();
      }
    } else if (isAudioActive && audioIdleTimer === undefined) {
      audioIdleTimer = window.setTimeout(() => {
        audioIdleTimer = undefined;
        isAudioActive = false;
        syncCompactState();
      }, 1500);
    }
    drawSpectrumBars(vals);
  });

  await listen<MediaUiPayload>("media-state", (ev) => {
    updateMediaUi(ev.payload);
  });

  await listen<BarMode>("mode-changed", (ev) => {
    if (MODES.includes(ev.payload) && ev.payload !== activeMode) {
      selectMode(ev.payload, false);
    }
  });

  await listen<boolean>("file-drag-hover", (ev) => {
    if (ev.payload) {
      if (activeMode !== "shelf") {
        selectMode("shelf", false);
      }
      shellEl.classList.add("drag-active");
      dropBanner.textContent =
        shelfTab === "perm"
          ? "Lepas file ke Rak Permanen"
          : "Lepas file ke Rak Sementara";
      dropBanner.hidden = false;
    } else {
      shellEl.classList.remove("drag-active");
      dropBanner.hidden = true;
    }
  });

  await listen<number>("file-drag-dropped", (ev) => {
    shellEl.classList.remove("drag-active");
    dropBanner.hidden = true;
    const n = ev.payload || 1;
    announce(
      shelfTab === "perm"
        ? `${n} file disimpan Permanen`
        : `${n} file masuk Rak Sementara`
    );
  });

  await listen<ShelfStatePayload>("shelf-updated", (ev) => {
    temporaryShelf = ev.payload.temporaryShelf;
    permanentShelf = ev.payload.permanentShelf;
    renderShelf();
  });

  await listen<ClipboardEntry[]>("clipboard-updated", (ev) => {
    clipboardItems = ev.payload;
    renderClipboard();
  });

  await listen<AppSettings>("settings-updated", (ev) => {
    permanentShelf = ev.payload.permanentShelf;
    applySettingsToUi(ev.payload);
    renderShelf();
  });

  // Hydrate initial state
  const boot = await invoke<BootstrapPayload>("get_bootstrap_state");
  temporaryShelf = boot.temporaryShelf;
  permanentShelf = boot.permanentShelf;
  clipboardItems = boot.clipboardItems;
  applySettingsToUi(boot.settings);
  renderShelf();
  renderClipboard();
  selectMode(boot.settings.activeMode || "music", false);
}

void init();
