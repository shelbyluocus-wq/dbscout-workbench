import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { irisJob } from "./databaseIris.js";
import { createIrisPainter } from "./irisPainter.js";

const wait = (time = 0) => new Promise((resolve) => setTimeout(resolve, time));
const job = (name, size = 1) => irisJob({ name, tables: [{ tableName: "hero", dataSizeBytes: size }], size: 20 });

const { document } = globalThis;
afterEach(() => { globalThis.document = document; });

// A worker that is told when to answer.
function fakeWorker() {
  const worker = {
    asked: [],
    terminated: false,
    postMessage(message) { worker.asked.push(message); },
    terminate() { worker.terminated = true; },
    answer({ id }, rest = {}) {
      const image = { closed: false, close() { image.closed = true; } };
      worker.onmessage({ data: { id, image, order: Uint32Array.of(0), reach: Float32Array.of(1), ...rest } });
    },
  };
  return worker;
}

test("a picture is painted once, kept, and painted again only when the tables have changed", async () => {
  const worker = fakeWorker();
  const painter = createIrisPainter({ createWorker: () => worker });
  assert.equal(painter.recall("shop"), null);
  // Two places that ask for the same eye at the same time get the same picture.
  const both = [painter.paint("shop", job("shop")), painter.paint("shop", job("shop"))];
  assert.equal(worker.asked.length, 1);
  worker.answer(worker.asked[0]);
  const [first, second] = await Promise.all(both);
  assert.equal(first, second);
  assert.deepEqual(first.names, ["hero"]);
  assert.equal(painter.recall("shop"), first);
  assert.equal(await painter.paint("shop", job("shop")), first);
  assert.equal(worker.asked.length, 1);

  const changed = painter.paint("shop", job("shop", 2));
  assert.equal(worker.asked.length, 2);
  // Until the new one is ready the last one stays.
  assert.equal(painter.recall("shop"), first);
  worker.answer(worker.asked[1]);
  assert.notEqual(await changed, first);
});

test("only so many pictures are kept, and those let go give their memory back", async () => {
  const worker = fakeWorker();
  const painter = createIrisPainter({ createWorker: () => worker });
  const pictures = [];
  for (let index = 0; index < 24; index += 1) {
    const picture = painter.paint(`db_${index}`, job(`db_${index}`));
    worker.answer(worker.asked[index]);
    pictures.push(await picture);
  }
  assert.equal(painter.recall("db_0"), null);
  assert.equal(pictures[0].image.closed, true);
  assert.equal(painter.recall("db_23"), pictures[23]);
  assert.equal(pictures[23].image.closed, false);
});

test("a worker without work goes away, and another one comes when there is work again", async () => {
  const workers = [];
  const painter = createIrisPainter({ createWorker: () => { workers.push(fakeWorker()); return workers.at(-1); }, rest: 5 });
  const first = painter.paint("a", job("a"));
  await wait(15);
  assert.equal(workers[0].terminated, false, "not while it is painting");
  workers[0].answer(workers[0].asked[0]);
  await first;
  await wait(15);
  assert.equal(workers[0].terminated, true);
  const second = painter.paint("b", job("b"));
  assert.equal(workers.length, 2);
  workers[1].answer(workers[1].asked[0]);
  await second;
});

test("where a worker cannot draw, the page paints a little at a time while nothing else goes on", async () => {
  const context = new Proxy({}, {
    get: (target, name) => target[name] ?? (/Gradient$/.test(String(name)) ? () => ({ addColorStop() {} }) : () => {}),
    set: (target, name, value) => { target[name] = value; return true; },
  });
  globalThis.document = { createElement: () => ({ getContext: () => context }) };
  let turns = 0;
  const idle = (run) => { turns += 1; setTimeout(run); };
  const givesUp = fakeWorker();
  givesUp.postMessage = ({ id }) => setTimeout(() => givesUp.onmessage({ data: { id, error: "no 2d context" } }));
  for (const [reason, createWorker] of Object.entries({
    "there is none": () => null,
    "it cannot be started": () => { throw new Error("blocked"); },
    "it cannot draw": () => givesUp,
  })) {
    const picture = await createIrisPainter({ createWorker, idle }).paint("shop", job("shop"));
    assert.deepEqual([picture.names, picture.image.width], [["hero"], 20], reason);
  }
  assert.equal(givesUp.terminated, true);
  assert.ok(turns >= 3, "every one of them waited for a quiet moment");
});
