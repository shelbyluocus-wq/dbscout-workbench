import assert from "node:assert/strict";
import { test } from "node:test";
import { readdirSync, readFileSync } from "node:fs";

import { useDatabasePortrait } from "./composables/databasePortrait.js";

const root = new URL("./", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");

// The preference is read when its module loads, so every case loads its own copy.
let copies = 0;
async function loadWith(stored) {
  const saved = new Map(stored === undefined ? [] : [["dbscout_cat_eyes", stored]]);
  const listeners = [];
  globalThis.localStorage = {
    getItem: (key) => saved.get(key) ?? null,
    setItem: (key, value) => saved.set(key, value),
  };
  globalThis.addEventListener = (type, listener) => { if (type === "storage") listeners.push(listener); };
  copies += 1;
  const module = await import(`./composables/useCatEyes.js?copy=${copies}`);
  return { ...module.useCatEyes(), saved, elsewhere: (value) => { saved.set("dbscout_cat_eyes", value); listeners.forEach((listener) => listener({ key: "dbscout_cat_eyes" })); } };
}

test("cat eyes are off until somebody switches them on, and the choice is kept", async () => {
  const fresh = await loadWith(undefined);
  assert.equal(fresh.catEyes.value, false);
  fresh.setCatEyes(true);
  assert.equal(fresh.catEyes.value, true);
  assert.equal(fresh.saved.get("dbscout_cat_eyes"), "1");
  fresh.setCatEyes(false);
  assert.equal(fresh.saved.get("dbscout_cat_eyes"), "0");
  assert.equal((await loadWith("1")).catEyes.value, true);
  assert.equal((await loadWith("anything else")).catEyes.value, false);
});

test("another window of the workbench follows the switch", async () => {
  const window = await loadWith("0");
  window.elsewhere("1");
  assert.equal(window.catEyes.value, true);
});

test("the settings offer them as a switch", () => {
  const sidebar = read("components/WorkbenchSidebar.vue");
  assert.match(sidebar, /<input class="wb-switch" type="checkbox" role="switch" :checked="catEyes" @change="setCatEyes\(\$event\.target\.checked\)" \/>/);
});

test("while they are off nothing about them is loaded, and no place shows one unasked", () => {
  const EYES = ["DatabaseIris", "DatabasePortrait", "SleepingEye"];
  for (const file of ["MySqlWorkbench.vue", ...readdirSync(new URL("components/", root)).filter((name) => name.endsWith(".vue")).map((name) => `components/${name}`)]) {
    if (EYES.some((eye) => file.endsWith(`/${eye}.vue`))) continue;
    const source = read(file);
    for (const eye of EYES) {
      assert.doesNotMatch(source, new RegExp(`import ${eye} from`), `${file} loads ${eye} at once`);
      for (const [tag] of source.matchAll(new RegExp(`<${eye}\\b[^>]*>`, "g"))) {
        const before = source.slice(0, source.indexOf(tag)).split("\n").slice(-2).join("\n");
        assert.match(`${before}${tag}`, /v-if="catEyes\b/, `${file} shows ${eye} only when asked`);
      }
    }
  }
});

test("an eye is a still picture: nothing about it moves or repeats", () => {
  for (const file of ["DatabaseIris.vue", "DatabasePortrait.vue", "SleepingEye.vue"]) {
    const source = read(`components/${file}`);
    assert.doesNotMatch(source, /animation\s*:|@keyframes|requestAnimationFrame|setInterval/, file);
  }
  // It is asked for in a quiet moment, never while its page is being built.
  assert.match(read("components/DatabaseIris.vue"), /whenIdle\(async \(\) => \{\s*const next = await painter\.paint\(/);
});

test("the portrait follows the home in front; one that left does not take down its successor", () => {
  const home = useDatabasePortrait();
  const inspector = useDatabasePortrait();
  home.present({ id: "home-1", name: "game_db" });
  assert.equal(inspector.portrait.value.name, "game_db");
  home.present({ id: "home-2", name: "log_db" });
  // The first home unmounts after the second has presented itself.
  home.withdraw("home-1");
  assert.equal(inspector.portrait.value.name, "log_db");
  home.withdraw("home-2");
  assert.equal(inspector.portrait.value, null);
});
