function text(value) {
  return String(value ?? "");
}

function identityOf(source = {}) {
  return {
    connectionId: text(source.connectionId || source.connection_id),
    database: text(source.database),
    tableName: text(source.tableName || source.table_name || source.name),
  };
}

// Carry only the user's edit through the audited preview/apply path. The
// backend reads the current column definition and binds it to both signatures.
export async function applySchemaComment(invokeWorkbench, source, target, nextComment) {
  const columnName = target?.kind === "table" ? null : text(target?.columnName);
  if (columnName === "") return { status: "missing-column", columnName };
  const payload = {
    ...identityOf(source),
    draft: { columnName, expectedComment: text(target?.comment), comment: text(nextComment) },
  };
  try {
    const preview = await invokeWorkbench("preview_table_design_change", payload);
    if (preview?.conflicts?.length) return { status: "conflict", message: preview.conflicts[0] };
    if (preview?.hasChanges === false) return { status: "unchanged", preview };
    const previewSignature = preview?.previewSignature || preview?.signature;
    const schemaSignature = preview?.schemaSignature || preview?.sourceSignature;
    if (!previewSignature || !schemaSignature || !preview?.statements?.length) return { status: "invalid-preview" };
    const result = await invokeWorkbench("apply_table_design_change", { ...payload, schemaSignature, previewSignature });
    return { status: "applied", result, schema: result?.schema || result, preview };
  } catch (error) {
    const message = text(error?.message || error);
    if (message === "schema-comment:missing-column") return { status: "missing-column", columnName };
    if (message === "schema-comment:stale" || message.includes("signature mismatch")) return { status: "stale" };
    if (message === "Cannot preserve the original MySQL column definition") return { status: "invalid-preview" };
    throw error;
  }
}
