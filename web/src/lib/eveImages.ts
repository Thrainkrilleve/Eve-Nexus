// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/** CCP's public image server (https://images.evetech.net). Sizes must be powers of two, 32–1024. */
export type ImageKind = "characters" | "corporations" | "alliances";
export type ImageSize = 32 | 64 | 128 | 256 | 512 | 1024;

/** Portraits go up to 1024 px; corporation and alliance logos stop at 256 px. */
export function evePortrait(kind: ImageKind, id: number, size: ImageSize = 64): string {
  const variant = kind === "characters" ? "portrait" : "logo";
  const capped = kind === "characters" ? size : (Math.min(size, 256) as ImageSize);
  return `https://images.evetech.net/${kind}/${id}/${variant}?size=${capped}`;
}

/** Studio render of a ship or structure type, on a black background (blend with `screen`). */
export function typeRender(typeId: number, size: ImageSize = 512): string {
  return `https://images.evetech.net/types/${typeId}/render?size=${size}`;
}
