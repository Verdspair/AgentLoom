import { describe, expect, it } from "vitest";
import {
  deriveBlocksFromYaml,
  extractFormFromYaml,
  patchYamlWithForm,
  validateAdapterYamlLocal
} from "../lib/yamlBridge";

describe("yamlBridge lossless CST & Adapter v1 validation", () => {
  it("preserves user YAML comments and key order across form edits", () => {
    const commentedYaml = [
      "# custom top header note",
      "version: 1",
      "kind: Adapter",
      "id: demo-cli",
      "roots:",
      "  agentdata: agentData",
      "sources:",
      "  session-log:",
      "    kind: textLog",
      "    encoding: jsonl",
      "    rootId: agentdata",
      "    glob:",
      "      - sessions",
      "      - '*.jsonl'",
      "    fields:",
      "      sessionId: /session_id",
      "      role: /role",
      "      text: /message/text",
      "      timestamp: /observed_at",
      "options:",
      "  capture:",
      "    maxRecordBytes: 32768",
      "    maxScanFiles: 10000",
      "  retain:",
      "    rollbackSnapshots: 10",
      "  graphEnabled: true",
      "  handoffEnabled: true"
    ].join("\n");

    const extracted = extractFormFromYaml(commentedYaml);
    expect(extracted.parseError).toBeNull();
    expect(extracted.model.id).toBe("demo-cli");
    expect(extracted.model.maxRecordBytes).toBe(32768);

    const patched = patchYamlWithForm(commentedYaml, {
      ...extracted.model,
      rollbackSnapshots: 15,
      maxRecordBytes: 65536
    });

    expect(patched).toContain("# custom top header note");
    expect(patched).toContain("rollbackSnapshots: 15");
    expect(patched).toContain("maxRecordBytes: 65536");
    expect(validateAdapterYamlLocal(patched).valid).toBe(true);
  });

  it("blocks sensitive credential selectors, path traversal, and live SQLite WAL files", () => {
    const badTextLog = [
      "version: 1",
      "kind: Adapter",
      "id: bad-cli",
      "roots:",
      "  agentdata: agentData",
      "sources:",
      "  stolen:",
      "    kind: textLog",
      "    encoding: jsonl",
      "    rootId: agentdata",
      "    glob:",
      "      - '..'",
      "      - auth.json",
      "    fields:",
      "      sessionId: /session_id",
      "      text: /oauth_token"
    ].join("\n");

    const res = validateAdapterYamlLocal(badTextLog);
    expect(res.valid).toBe(false);
    expect(res.issues.some((i) => i.code === "PATH")).toBe(true);
    expect(res.issues.some((i) => i.code === "SENSITIVE")).toBe(true);

    const badSqlite = [
      "version: 1",
      "kind: Adapter",
      "id: bad-ide",
      "roots:",
      "  agentdata: agentData",
      "sources:",
      "  db:",
      "    kind: sqliteSlice",
      "    path:",
      "      rootId: agentdata",
      "      segments:",
      "        - storage",
      "        - demo.sqlite-wal",
      "    tables:",
      "      - name: platform_credentials",
      "        key: [id]",
      "        columns:",
      "          sessionId: id",
      "          text: secret_value"
    ].join("\n");

    const sqliteRes = validateAdapterYamlLocal(badSqlite);
    expect(sqliteRes.valid).toBe(false);
    expect(sqliteRes.issues.some((i) => i.code === "DENIED")).toBe(true);
    expect(sqliteRes.issues.some((i) => i.code === "SENSITIVE")).toBe(true);
  });

  it("derives orthogonal blocks accurately from Adapter YAML", () => {
    const sqliteYaml = [
      "version: 1",
      "kind: Adapter",
      "id: demo-ide",
      "roots:",
      "  agentdata: agentData",
      "sources:",
      "  transcript:",
      "    kind: sqliteSlice",
      "    path:",
      "      rootId: agentdata",
      "      segments: [storage, chat.sqlite]",
      "    tables:",
      "      - name: chat_event",
      "        key: [event_id]",
      "        columns:",
      "          sessionId: thread_id",
      "          text: body_text",
      "options:",
      "  graphEnabled: false",
      "  handoffEnabled: true"
    ].join("\n");

    expect(deriveBlocksFromYaml(sqliteYaml)).toEqual([
      "SqliteSliceBlock",
      "UhlHandoffBlock"
    ]);
  });
});
