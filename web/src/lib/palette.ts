// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect } from "react";
import { evePortrait } from "./eveImages";

/**
 * Derives the UI accent colour from a corporation (or alliance) logo, so every corp's
 * home screen picks up its own colours. CCP's image server sends `Access-Control-Allow-Origin: *`,
 * so the logo can be read in a canvas without a server proxy.
 */

export interface Accent {
  /** CSS colour usable as text, lines and fills on the dark UI (>= 4.5:1 against the canvas). */
  hex: string;
  /** Space-separated RGB for `rgb(var(--nx-accent-rgb) / <alpha>)`. */
  rgb: string;
}

export const DEFAULT_ACCENT: Accent = { hex: "#38bdf8", rgb: "56 189 248" };
const CANVAS_BG = [11, 15, 20]; // #0B0F14
const CACHE_PREFIX = "sovrel.accent.v1.";

type Rgb = [number, number, number];

function rgbToHsl([r, g, b]: Rgb): [number, number, number] {
  r /= 255; g /= 255; b /= 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h /= 6;
  return [h, s, l];
}

function hslToRgb(h: number, s: number, l: number): Rgb {
  const f = (n: number) => {
    const k = (n + h * 12) % 12;
    const a = s * Math.min(l, 1 - l);
    return Math.round(255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))));
  };
  return [f(0), f(8), f(4)];
}

function luminance([r, g, b]: Rgb | number[]): number {
  const c = [r, g, b].map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

export function contrast(a: Rgb | number[], b: Rgb | number[]): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/**
 * Picks the dominant *colourful* hue from RGBA pixels (greys, near-black and near-white are
 * ignored), then adjusts saturation and lightness until it reads well on the dark canvas.
 * Returns null for monochrome logos.
 */
export function accentFromPixels(data: Uint8ClampedArray): Accent | null {
  const BUCKETS = 36;
  const weight = new Array<number>(BUCKETS).fill(0);
  const sum = Array.from({ length: BUCKETS }, () => [0, 0, 0]);
  for (let i = 0; i < data.length; i += 4) {
    if (data[i + 3] < 200) continue;
    const px: Rgb = [data[i], data[i + 1], data[i + 2]];
    const [h, s, l] = rgbToHsl(px);
    if (s < 0.25 || l < 0.12 || l > 0.92) continue;
    const b = Math.floor(h * BUCKETS) % BUCKETS;
    const w = s * (1 - Math.abs(l - 0.5));
    weight[b] += w;
    sum[b][0] += px[0] * w; sum[b][1] += px[1] * w; sum[b][2] += px[2] * w;
  }
  // Smooth across neighbouring buckets so a gradient counts as one colour.
  let best = -1, bestW = 0;
  for (let b = 0; b < BUCKETS; b++) {
    const w = weight[b] + 0.5 * (weight[(b + 1) % BUCKETS] + weight[(b + BUCKETS - 1) % BUCKETS]);
    if (w > bestW) { bestW = w; best = b; }
  }
  const total = weight.reduce((a, b) => a + b, 0);
  if (best < 0 || total === 0 || weight[best] < 0.02 * (data.length / 4) * 0.1) return null;

  const avg: Rgb = [sum[best][0] / weight[best], sum[best][1] / weight[best], sum[best][2] / weight[best]];
  const [h, s] = rgbToHsl(avg);
  const sat = Math.min(0.9, Math.max(0.55, s));
  let rgb = hslToRgb(h, sat, 0.55);
  for (let l = 0.55; l <= 0.85 && contrast(rgb, CANVAS_BG) < 4.5; l += 0.02) rgb = hslToRgb(h, sat, l);
  const hex = "#" + rgb.map((v) => v.toString(16).padStart(2, "0")).join("");
  return { hex, rgb: rgb.join(" ") };
}

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => resolve(img);
    img.onerror = reject;
    img.src = url;
  });
}

export async function accentFromLogo(url: string): Promise<Accent | null> {
  const cached = localStorage.getItem(CACHE_PREFIX + url);
  if (cached) return cached === "none" ? null : (JSON.parse(cached) as Accent);
  const img = await loadImage(url);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 64;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(img, 0, 0, 64, 64);
  const accent = accentFromPixels(ctx.getImageData(0, 0, 64, 64).data);
  localStorage.setItem(CACHE_PREFIX + url, accent ? JSON.stringify(accent) : "none");
  return accent;
}

export function applyAccent(a: Accent) {
  const root = document.documentElement.style;
  root.setProperty("--nx-accent", a.hex);
  root.setProperty("--nx-accent-rgb", a.rgb);
}

/** Sets --nx-accent from the corporation logo, falling back to the alliance logo, then the default. */
export function useAllianceAccent(allianceId: number | null | undefined, corporationId: number | undefined) {
  useEffect(() => {
    let cancelled = false;
    (async () => {
      const sources: string[] = [];
      if (corporationId) sources.push(evePortrait("corporations", corporationId, 64));
      if (allianceId) sources.push(evePortrait("alliances", allianceId, 64));
      for (const url of sources) {
        try {
          const accent = await accentFromLogo(url);
          if (accent && !cancelled) return applyAccent(accent);
        } catch {
          /* image failed to load: try the next source */
        }
      }
      if (!cancelled) applyAccent(DEFAULT_ACCENT);
    })();
    return () => {
      cancelled = true;
    };
  }, [allianceId, corporationId]);
}
