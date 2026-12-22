import assert from "node:assert/strict";
import { test } from "node:test";

import { compareNatural } from "./naturalOrder.js";

test("names sort the way people read them: case together, numbers as numbers", () => {
  assert.deepEqual(["stage10", "Hero", "stage2", "buff", "hero_skin"].sort(compareNatural),
    ["buff", "Hero", "hero_skin", "stage2", "stage10"]);
});
