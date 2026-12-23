// Who paints the databases' eyes (`databaseIris.js`), so that no click or scroll
// ever waits for one: a worker, or, where a worker cannot draw, this thread a few
// milliseconds at a time while nothing else goes on. A finished picture is kept,
// so an eye seen before is there at once and costs a single copy.
import { paintIris } from "./databaseIris.js";
import { whenIdle } from "./whenIdle.js";

const KEPT = 20;
const SLICE_MS = 3;
// How long a worker without work stays around.
const REST_MS = 20000;

function defaultWorker() {
  if (typeof Worker !== "function" || typeof OffscreenCanvas !== "function") return null;
  return new Worker(new URL("../workers/databaseIris.worker.js", import.meta.url), { type: "module" });
}

export function createIrisPainter({ createWorker = defaultWorker, idle = whenIdle, rest = REST_MS } = {}) {
  // By where the eye is shown: { signature, image, order, reach, names }.
  const pictures = new Map();
  const underway = new Map();
  const waiting = new Map();
  let worker = null;
  let workerFailed = false;
  let restTimer = 0;
  let lastId = 0;

  function keep(place, picture) {
    pictures.delete(place);
    pictures.set(place, picture);
    if (pictures.size <= KEPT) return;
    const [oldest, { image }] = pictures.entries().next().value;
    pictures.delete(oldest);
    image.close?.();
  }

  function letWorkerRest() {
    clearTimeout(restTimer);
    if (waiting.size) return;
    restTimer = setTimeout(() => {
      worker?.terminate();
      worker = null;
    }, rest);
    // Only Node, where the tests run, would stay up for it.
    restTimer.unref?.();
  }

  function giveUpWorker() {
    workerFailed = true;
    worker?.terminate();
    worker = null;
    for (const { job, resolve, reject } of waiting.values()) paintHere(job).then(resolve, reject);
    waiting.clear();
  }

  function startWorker() {
    if (worker || workerFailed) return worker;
    try {
      worker = createWorker();
    } catch {
      worker = null;
    }
    if (!worker) {
      workerFailed = true;
      return null;
    }
    worker.onmessage = ({ data }) => {
      const request = waiting.get(data.id);
      if (!request) return;
      if (data.error) {
        giveUpWorker();
        return;
      }
      waiting.delete(data.id);
      request.resolve(data);
      letWorkerRest();
    };
    worker.onerror = (event) => {
      event?.preventDefault?.();
      giveUpWorker();
    };
    return worker;
  }

  function paintHere(job) {
    return new Promise((resolve, reject) => {
      const image = document.createElement("canvas");
      image.width = Math.round(job.size * job.ratio);
      image.height = image.width;
      const steps = paintIris(image.getContext("2d"), job);
      const turn = () => {
        try {
          const until = performance.now() + SLICE_MS;
          do {
            const step = steps.next();
            if (step.done) {
              resolve({ image, ...step.value });
              return;
            }
          } while (performance.now() < until);
          idle(turn);
        } catch (error) {
          reject(error);
        }
      };
      idle(turn);
    });
  }

  function draw(job) {
    clearTimeout(restTimer);
    if (!startWorker()) return paintHere(job);
    return new Promise((resolve, reject) => {
      lastId += 1;
      waiting.set(lastId, { job, resolve, reject });
      worker.postMessage({ id: lastId, job });
    });
  }

  return {
    /** The last picture shown in a place, or null. */
    recall: (place) => pictures.get(place) || null,
    /** The picture a job asks for: kept, underway for another place alike, or new. */
    paint(place, job) {
      const { names, signature } = job.columns;
      const kept = pictures.get(place);
      if (kept?.signature === signature) return Promise.resolve(kept);
      const key = `${place}\u001f${signature}`;
      if (!underway.has(key)) {
        underway.set(key, draw(job).then(({ image, order, reach }) => {
          const picture = { signature, image, order, reach, names };
          keep(place, picture);
          return picture;
        }).finally(() => underway.delete(key)));
      }
      return underway.get(key);
    },
  };
}

let shared = null;
/** The one painter of this window. */
export function irisPainter() {
  shared ||= createIrisPainter();
  return shared;
}
