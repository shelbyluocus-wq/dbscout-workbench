import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { whenIdle } from "./whenIdle.js";

const { requestIdleCallback, cancelIdleCallback } = globalThis;
afterEach(() => { Object.assign(globalThis, { requestIdleCallback, cancelIdleCallback }); });
const wait = (time) => new Promise((resolve) => setTimeout(resolve, time));

test("without an idle callback the work waits a moment and can be cancelled", async () => {
  Object.assign(globalThis, { requestIdleCallback: undefined, cancelIdleCallback: undefined });
  const ran = [];
  whenIdle(() => ran.push("kept"), { pause: 5 });
  whenIdle(() => ran.push("cancelled"), { pause: 5 })();
  assert.deepEqual(ran, []);
  await wait(20);
  assert.deepEqual(ran, ["kept"]);
});

test("with one it is used with the given deadline", () => {
  const calls = [];
  Object.assign(globalThis, {
    requestIdleCallback: (run, options) => { calls.push(options.timeout); run({ timeRemaining: () => 1 }); return 7; },
    cancelIdleCallback: (handle) => calls.push(`cancel ${handle}`),
  });
  whenIdle((...args) => calls.push(args.length), { timeout: 250 })();
  assert.deepEqual(calls, [250, 0, "cancel 7"]);
});
