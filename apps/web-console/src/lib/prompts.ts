import type { ResolvedLocale } from "./i18n";

const AGENT_SETUP_PROMPT_ZH = [
  "请帮我配置本机的 AgentLoom 同步规则（本机服务已运行在 http://127.0.0.1:18790，可直接通过本机 HTTP 接口或 loom mcp --mode adapter 操作，无需我手动填路径或粘贴 YAML）：",
  "",
  "1. 主动发现（只读）：",
  "   - 先调用 GET http://127.0.0.1:18790/api/v1/adapters 与 GET /api/v1/peers 了解当前状态；",
  "   - 调用 POST http://127.0.0.1:18790/api/v1/adapters/discover-apps 寻找本机 AI 应用，并对发现的目录调用 POST /api/v1/adapters/preview-scope 获取真实的工作区与独立会话清单；",
  "   - 如果本机还有未被自动识别到的常用 AI 工具（例如 SQLite 存储），请只读检查其数据目录结构，严格跳过所有登录凭据、Cookie、Token 与活跃的 -wal/-shm 锁文件。",
  "",
  "2. 先和我讨论同步需求（确认前不要保存）：",
  "   - 把你找到的「AI 应用 → 工作区 / 独立会话」清单清晰展示给我；",
  "   - 询问我：要接入哪些应用？每个应用是同步全部会话（含后续新会话），还是只同步我指定的某些工作区/独立会话？是否保持默认仅同步历史会话与接力？",
  "",
  "3. 确认后直接配好并启动同步：",
  "   - 如需自定义规则可先读取 GET /api/v1/adapters/schema，并调用 POST /api/v1/adapters/validate 校验通过；",
  "   - 调用 POST /api/v1/adapters/save 提交 configYaml、agentDataDir、displayName 与 syncScope（mode: \"all\" 或 \"selected\" + includeWorkspaces / includeSessions / includeStandalone）；",
  "   - 若需要按 AI 应用配置同步路线（支持一对多、跨 AI 应用互转、以及在目标设备新建工作区目录），先调用 GET /api/v1/routes 查看各设备应用与工作区目录，再通过 POST /api/v1/routes、PUT /api/v1/routes/{id}、DELETE /api/v1/routes/{id} 管理路线（source/target/direction/writeMode/overwriteStrategy/workspaceMode 均支持 LWW 自动跨设备同步）；设备级暂停与中转可通过 PUT /api/v1/peers/{id}/policy 设置；",
  "   - 若需要整理多台设备在同一工作区的全部进度并按本机环境校准，可调用 GET /api/v1/workspaces/{id}/multi-device-context 汇总，与我讨论确认后再调用 POST /api/v1/workspaces/{id}/consolidate 安全落盘（写前自动快照）；",
  "   - 最后调用 POST /api/v1/sync/now 立即开始同步并向我汇报结果。"
].join("\n");

const AGENT_SETUP_PROMPT_EN = [
  "Please help me configure AgentLoom sync on this computer (the local service is already running at http://127.0.0.1:18790; call it directly via local HTTP or `loom mcp --mode adapter` so I do not need to enter paths or paste YAML manually):",
  "",
  "1. Discover proactively (read-only):",
  "   - Check GET http://127.0.0.1:18790/api/v1/adapters and GET /api/v1/peers for current status;",
  "   - Call POST http://127.0.0.1:18790/api/v1/adapters/discover-apps to find local AI tools, then POST /api/v1/adapters/preview-scope on each found folder to list its real workspaces and standalone sessions;",
  "   - If other AI tools on this machine use SQLite or custom layouts not auto-detected, inspect their data directories read-only while strictly skipping credentials, cookies, tokens, and live -wal/-shm files.",
  "",
  "2. Discuss my sync requirements BEFORE saving anything:",
  "   - Show me a clear list of discovered Apps -> Workspaces / Standalone Sessions;",
  "   - Ask me: which apps I want to connect, whether each should sync all sessions (including future ones) or only specific workspaces/standalone sessions, and whether to keep the default history-and-handoff-only mode.",
  "",
  "3. Apply and start syncing directly after I confirm:",
  "   - Reference GET /api/v1/adapters/schema if writing custom YAML, and verify via POST /api/v1/adapters/validate;",
  "   - Call POST /api/v1/adapters/save with configYaml, agentDataDir, displayName, and syncScope (mode: \"all\" or \"selected\" plus includeWorkspaces / includeSessions / includeStandalone);",
  "   - For AI-app-centric sync routes (1-to-Many fan-out, cross-app transfer, or creating a new target workspace folder), inspect GET /api/v1/routes for all device catalogs, then manage routes via POST /api/v1/routes, PUT /api/v1/routes/{id}, and DELETE /api/v1/routes/{id} (LWW-synced across peers); use PUT /api/v1/peers/{id}/policy for device-level pause or relay toggles;",
  "   - To consolidate multi-device progress for a workspace and adapt it to my local environment, inspect GET /api/v1/workspaces/{id}/multi-device-context, discuss the plan with me, and apply via POST /api/v1/workspaces/{id}/consolidate (auto pre-write snapshot);",
  "   - Finally call POST /api/v1/sync/now to start syncing immediately and report back."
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
