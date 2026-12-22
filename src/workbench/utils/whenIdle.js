/**
 * Runs `run` at the next quiet moment, at the latest after `timeout` ms.
 * Returns a function that cancels it. WebKit has no idle callback; a short
 * pause there still lets the frame in progress finish first.
 */
export function whenIdle(run, { timeout = 400, pause = 60 } = {}) {
  const { requestIdleCallback: request, cancelIdleCallback: cancel } = globalThis;
  if (typeof request === "function") {
    const handle = request(() => run(), { timeout });
    return () => cancel(handle);
  }
  const handle = setTimeout(run, pause);
  return () => clearTimeout(handle);
}

/**
 * Runs `run` once the next frame is on screen, for small work that frame should
 * not wait for. Returns a function that cancels it.
 */
export function afterFrame(run) {
  let timer = 0;
  const frame = requestAnimationFrame(() => { timer = setTimeout(run); });
  return () => { cancelAnimationFrame(frame); clearTimeout(timer); };
}
