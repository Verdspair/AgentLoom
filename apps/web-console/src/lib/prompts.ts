import type { ResolvedLocale } from "./i18n";

const AGENT_SETUP_PROMPT_ZH = [
  "请帮我为本机 AI 工具数据目录生成并配置 AgentLoom 同步规则（YAML）。",
  "先执行 `loom inspect <目录>`（或通过 `loom mcp`）查看目录结构与字段，只保留会话日志或聊天表，跳过登录凭据、Cookie、Token 及活跃的 -wal/-shm 文件。",
  "完成后可直接通过 `loom adapter apply` 应用，或直接输出可用 YAML，我会在 AgentLoom 中粘贴保存。"
].join("\n");

const AGENT_SETUP_PROMPT_EN = [
  "Please generate and apply an AgentLoom sync adapter configuration (YAML) for my local AI coding tool data directory.",
  "Run `loom inspect <dir>` (or use `loom mcp`) to inspect the folder layout and fields. Keep only session logs or chat tables, and exclude login credentials, cookies, tokens, and live -wal/-shm files.",
  "When ready, apply it with `loom adapter apply` or output the valid YAML so I can paste and save it in AgentLoom."
].join("\n");

export function getAgentSetupPrompt(locale: ResolvedLocale = "zh-CN"): string {
  return locale === "en" ? AGENT_SETUP_PROMPT_EN : AGENT_SETUP_PROMPT_ZH;
}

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
