import { t } from "../i18n/index.js";

/** What the import does to a row, in the words of the filter above the rows. */
export function rowStateLabel(status) {
  if (status === "inserted") return t('m_0006d696d8e1');
  if (status === "updated") return t('m_37090f456516');
  if (status === "deleted") return t('m_2f9daa828907');
  if (status === "unchanged") return t('m_43d477cc5ddb');
  return t('m_428fb8bfeecf');
}

/** Where the values of a row were read: its line in the file, or the database. */
export function rowOriginText(row) {
  if (row.status === "deleted") return t("comparison.inDatabase");
  return row.row ? t("comparison.inFile", { row: row.row }) : "";
}

export function rowIdentityText(row) {
  const entries = Object.entries(row.identity || {});
  if (!entries.length) return "";
  return entries.map(([key, value]) => `${key}=${value}`).join(" · ");
}

/** One line about a row; its parts that are not known are left out. */
export function describeRow(row, { state = true } = {}) {
  return [state && rowStateLabel(row.status), rowIdentityText(row), rowOriginText(row)]
    .filter(Boolean)
    .join(" · ");
}

/** Said in place of the values on the side that does not have the row. */
export function absentRowText(row, side) {
  if (row.status === "error") return side === "after" ? String(row.error || "") : "";
  if (side === "after" && row.status === "deleted") return t("comparison.absentInFile");
  if (side === "before" && row.status === "inserted") return t("comparison.absentInDatabase");
  return "";
}
