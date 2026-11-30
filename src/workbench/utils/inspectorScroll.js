export function visibleTargetScrollDelta({
  containerTop,
  containerBottom,
  targetTop,
  targetBottom,
  occluderTop = null,
  gap = 0,
}) {
  const top = Number(containerTop);
  const bottom = Number(containerBottom);
  const itemTop = Number(targetTop);
  const itemBottom = Number(targetBottom);
  if (![top, bottom, itemTop, itemBottom].every(Number.isFinite) || bottom <= top) return 0;

  const hasOccluder = occluderTop !== null
    && occluderTop !== undefined
    && occluderTop !== ''
    && Number.isFinite(Number(occluderTop));
  const overlayTop = hasOccluder ? Number(occluderTop) : null;
  const visibleBottom = hasOccluder
    ? Math.min(bottom, overlayTop - Math.max(0, Number(gap) || 0))
    : bottom;
  const visibleHeight = Math.max(0, visibleBottom - top);
  const targetHeight = Math.max(0, itemBottom - itemTop);

  if (itemTop < top) return itemTop - top;
  if (itemBottom <= visibleBottom) return 0;
  if (targetHeight > visibleHeight) return itemTop - top;
  return itemBottom - visibleBottom;
}

// Field positions only hold once the inspector has its final width: while it
// is collapsed or still widening, every remark wraps into a tall column and a
// reveal measured then scrolls far past its field.
export function createSettledReveal(getPanel) {
  let pending = null;

  function isSettled() {
    const panel = getPanel();
    if (!panel || panel.clientWidth <= 0) return false;
    return !panel.getAnimations?.().some((animation) => animation.transitionProperty === "width");
  }

  function flush() {
    if (!pending || !isSettled()) return;
    const reveal = pending;
    pending = null;
    reveal();
  }

  return {
    request(reveal) {
      pending = reveal;
      flush();
    },
    flush,
  };
}
