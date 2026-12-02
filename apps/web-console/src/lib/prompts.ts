export const AI_COLLAB_ADAPTER_PROMPT = [
  "请帮我为本机 Agent 数据目录生成一份 AgentLoom 配置（YAML）。",
  "通过 loom mcp 先查看目录结构和字段，只保留会话记录或聊天表，跳过登录凭据、Cookie、Token 及活跃的 -wal/-shm 文件。",
  "完成后直接输出可用的 YAML，我会在 AgentLoom 中粘贴保存。"
].join("\n");

export const TERMUX_START_DAEMON_COMMAND =
  "loom daemon --bind 0.0.0.0:18790 --device-name android-termux";

export const SAMPLE_EXTERNAL_RECIPE_YAML = [
  "version: 1",
  "kind: Adapter",
  "id: community-jsonl-demo",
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
  "      id: /record_id",
  "      sessionId: /session_id",
  "      role: /role",
  "      text: /message/text",
  "      timestamp: /observed_at",
  "options:",
  "  capture:",
  "    maxRecordBytes: 32768",
  "  retain:",
  "    rollbackSnapshots: 10",
  "  graphEnabled: true",
  "  handoffEnabled: true"
].join("\n");

export const DEFAULT_MANUAL_ADAPTER_YAML = [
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
  "      id: /record_id",
  "      sessionId: /session_id",
  "      role: /role",
  "      text: /message/text",
  "      timestamp: /observed_at",
  "options:",
  "  capture:",
  "    maxRecordBytes: 65536",
  "    maxScanFiles: 10000",
  "  retain:",
  "    rollbackSnapshots: 10",
  "  graphEnabled: true",
  "  handoffEnabled: true"
].join("\n");
