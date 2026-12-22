// The light of a database switch. It starts under the tab that was picked, parts
// to both sides, wraps round the sheet's top corners and runs out down its
// edges. Every value it needs is worked out here, before it starts, as keyframes
// of transform and opacity: the browser then plays them without the page, so the
// light stays even while the new tab is still being built.

export const SHEET_GLOW_DURATION = 1000;
// Outer radius of the sheet's outline: --wb-workspace-corner-radius plus its hairline.
export const SHEET_GLOW_RADIUS = 13;
// Length the streak is painted at; the keyframes only ever make it shorter.
export const SHEET_GLOW_STREAK = 900;

const STEPS = 48;
const LONGEST_SHARE = 0.42;
const SHORTEST = 90;

// Quick off the mark, then one long glide.
const travel = (time) => 1 - (1 - time) ** 2.3;
const pace = (time) => (1 - time) ** 1.3;
// It dissolves on the way down instead of crawling into the lower corners.
const fade = (time) => {
  const gone = clamp((time - 0.42) / 0.5, 0, 1);
  return 1 - gone * gone * (3 - 2 * gone);
};
const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
const tidy = (value) => Math.round(value * 1000) / 1000;

function streakAt(time, distance, longest) {
  const head = distance * travel(time);
  // Fast light draws a long streak, slow light a short one; it never reaches
  // back beyond the place it came from.
  return { head, length: Math.min(head, SHORTEST + (longest - SHORTEST) * pace(time)) };
}

// How bright the streak is `behind` pixels behind its head (matches its gradient).
function brightness(behind, length) {
  if (behind < 0 || length <= 0) return 0;
  return clamp(1 - behind / length, 0, 1) ** 1.4;
}

function sideKeyframes({ along, height, radius, distance, longest }) {
  const corner = (Math.PI / 2) * radius;
  const top = [];
  const arc = [];
  const edge = [];
  for (let step = 0; step <= STEPS; step += 1) {
    const time = step / STEPS;
    const { head, length } = streakAt(time, distance, longest);
    const scale = tidy(Math.max(length, 0.5) / SHEET_GLOW_STREAK);
    const opacity = tidy(fade(time));
    top.push({ offset: time, shift: tidy(head), scale, opacity });
    arc.push({ offset: time, opacity: tidy(opacity * brightness(head - along - corner / 2, length)) });
    edge.push({ offset: time, shift: tidy(head - along - corner), scale, opacity });
  }
  return { along, height, top, arc, edge };
}

/**
 * Keyframes for both halves of the light on a sheet of `width` by `height`
 * pixels that starts at `origin` (pixels from the sheet's left edge). `shift` is
 * how far the streak's head has come along its strip, `scale` its length as a
 * share of SHEET_GLOW_STREAK, `opacity` how bright it still is. Returns null when
 * the sheet is too small.
 */
export function sheetGlowKeyframes(width, height, origin, { radius = SHEET_GLOW_RADIUS } = {}) {
  const w = Number(width) || 0;
  const h = Number(height) || 0;
  if (w < radius * 4 || h < radius * 2) return null;
  const start = clamp(Number.isFinite(origin) ? origin : w / 2, radius * 2, w - radius * 2);
  const reach = Math.max(start, w - start) - radius + (Math.PI / 2) * radius + (h - radius);
  const longest = clamp(reach * LONGEST_SHARE, SHORTEST, SHEET_GLOW_STREAK);
  // Both halves keep the same pace; the longer way also has to let the streak run out.
  const shared = { height: h - radius, radius, distance: reach + SHORTEST, longest };
  return {
    start,
    left: sideKeyframes({ ...shared, along: start - radius }),
    right: sideKeyframes({ ...shared, along: w - radius - start }),
  };
}
