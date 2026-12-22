// The open outline a switch glow travels: from the sheet's bottom left corner up,
// across the top and down to the bottom right one, in the sheet's own pixels so
// its corners stay round at every window size.

export const SHEET_GLOW_RADIUS = 13;

export function sheetGlowPath(width, height, { radius = SHEET_GLOW_RADIUS, inset = 1 } = {}) {
  const w = Number(width) || 0;
  const h = Number(height) || 0;
  if (w < radius * 2 + inset * 2 || h < radius + inset) return "";
  const right = w - inset;
  return [
    `M${inset} ${h}`, `V${inset + radius}`,
    `A${radius} ${radius} 0 0 1 ${inset + radius} ${inset}`, `H${right - radius}`,
    `A${radius} ${radius} 0 0 1 ${right} ${inset + radius}`, `V${h}`,
  ].join("");
}
