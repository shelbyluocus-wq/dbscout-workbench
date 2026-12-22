// Paints a database's eye off the main thread and hands the finished picture over.
import { paintIris } from "../utils/databaseIris.js";

self.onmessage = ({ data: { id, job } }) => {
  try {
    const pixels = Math.round(job.size * job.ratio);
    const canvas = new OffscreenCanvas(pixels, pixels);
    const steps = paintIris(canvas.getContext("2d"), job);
    let step = steps.next();
    while (!step.done) step = steps.next();
    const { order, reach } = step.value;
    const image = canvas.transferToImageBitmap();
    self.postMessage({ id, image, order, reach }, [image, order.buffer, reach.buffer]);
  } catch (error) {
    self.postMessage({ id, error: String(error?.message || error) });
  }
};
