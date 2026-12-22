import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { language } from "../i18n/index.js";
import { absentRowText, describeRow, rowIdentityText, rowOriginText, rowStateLabel } from "./comparisonLabels.js";

const before = language.locale.value;
afterEach(() => language.setLanguage(before));

test("a compared row is described by what is known about it", () => {
  language.setLanguage("zh-CN");
  const row = { status: "updated", row: 4, identity: { id: "7", lang: "tw" } };
  assert.equal(rowIdentityText(row), "id=7 · lang=tw");
  assert.equal(describeRow(row), "修改 · id=7 · lang=tw · Excel 第 4 行");
  assert.equal(describeRow(row, { state: false }), "id=7 · lang=tw · Excel 第 4 行");
  // Without a key, without a line in the file: nothing is made up for them.
  assert.equal(describeRow({ status: "inserted", row: null, identity: {} }), "新增");
  assert.equal(rowOriginText({ status: "deleted", row: 9 }), "数据库现有行");
  assert.equal(rowStateLabel("anything else"), "异常");
});

test("the side without a row says so, in the language of the app", () => {
  language.setLanguage("zh-CN");
  assert.match(absentRowText({ status: "deleted" }, "after"), /Excel 中没有/);
  assert.match(absentRowText({ status: "inserted" }, "before"), /数据库中没有/);
  for (const [status, side] of [["deleted", "before"], ["inserted", "after"], ["updated", "after"], ["unchanged", "before"]]) {
    assert.equal(absentRowText({ status }, side), "", `${status} ${side}`);
  }
  // A row that could not be compared gives its reason once.
  const failed = { status: "error", error: "id must be a number" };
  assert.deepEqual([absentRowText(failed, "after"), absentRowText(failed, "before")], ["id must be a number", ""]);
  language.setLanguage("en");
  assert.match(absentRowText({ status: "deleted" }, "after"), /^Not in the Excel file/);
});
