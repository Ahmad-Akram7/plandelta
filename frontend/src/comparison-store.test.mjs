import test from "node:test";
import assert from "node:assert/strict";
import {
  deleteComparisonSession,
  listComparisonSessions,
  loadComparisonSession,
  saveComparisonSession,
} from "./comparison-store.ts";

test("saves, lists, loads and deletes a comparison session", { skip: typeof indexedDB === "undefined" }, async () => {
  const id = `test-${Date.now()}-${Math.random()}`;
  const session = {
    id,
    savedAt: 123,
    title: "A101 to A102 · Page 2",
    comparison: { pageNumber: 2, preview: "data:image/png;base64,AA==" },
    reviewStatuses: { "p2-r1": "confirmed" as const },
  };

  await saveComparisonSession(session);
  assert.deepEqual(await loadComparisonSession(id), session);
  assert.ok((await listComparisonSessions()).some((item) => item.id === id));
  await deleteComparisonSession(id);
  assert.equal(await loadComparisonSession(id), undefined);
});
