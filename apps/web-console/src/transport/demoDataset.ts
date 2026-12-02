import type {
  AdaptersResponse,
  ConflictsResponse,
  NetworkAdminResponse,
  OverviewResponse,
  SettingsResponse,
  WorkspacesResponse
} from "../types/loom";

export interface DemoStoreSnapshot {
  overview: OverviewResponse;
  adapters: AdaptersResponse;
  workspaces: WorkspacesResponse;
  conflicts: ConflictsResponse;
  network: NetworkAdminResponse;
  settings: SettingsResponse;
}

export function createInitialDemoState(): DemoStoreSnapshot {
  const nowIso = new Date().toISOString();
  const minAgo = (mins: number) => new Date(Date.now() - mins * 60_000).toISOString();

  return {
    overview: {
      localDeviceId: "dev_alice_mac",
      localDeviceName: "alice-mac",
      onlineDevices: 4,
      totalDevices: 6,
      activeForkCount: 1,
      pendingDraftCount: 1,
      pendingApplyQueue: [
        {
          queueId: "q_apply_01",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          sessionId: "sess_demo_01",
          blockingProcess: "code-agent-cli",
          blockingPid: 48210,
          reasonCode: "TARGET_PROCESS_ACTIVE",
          queuedAt: minAgo(3)
        }
      ],
      todayActiveSessions: 4,
      todayTurns: 27,
      resources: {
        coreDaemonMiB: 31.4,
        coreDaemonCpuPct: 0.2,
        sidecarRunning: true,
        sidecarMiB: 118.6,
        sidecarCpuPct: 0.4,
        webviewTransientMiB: 136.0,
        catalogState: "ready",
        observedAt: nowIso
      },
      sessions: [
        {
          id: "sess_demo_01",
          title: "拆分 API 鉴权边界并补充单元测试",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          branch: "main",
          syncStage: "verified_applied",
          quality: "sealed",
          status: "queued_apply",
          turnCount: 14,
          summary: "已完成路由级权限中间件拆分，新增 18 条合成测试用例，待目标 CLI 退出后自动应用最新检查点。",
          updatedAt: minAgo(2),
          canResumeLocally: true,
          latestSnapshotId: "snap_0042",
          checkpointRef: "chk_demo_app_0094"
        },
        {
          id: "sess_demo_02",
          title: "重构本地缓存失效与并发锁边界",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          adapterId: "demo-ide",
          agentLabel: "IdeAgent-B",
          branch: "feat/cache-guard",
          syncStage: "authorized_closure_ready",
          quality: "observed",
          status: "forked",
          turnCount: 9,
          summary: "离线期间 alice-mac 与 alice-win 分别推进了缓存失效逻辑与并发边界测试，已自动保留双分叉。",
          updatedAt: minAgo(18),
          canResumeLocally: false,
          resumeBlockedReason: "存在未裁决的离线并发分叉，请先查看分叉或复制 UHL 接力包。",
          latestSnapshotId: "snap_0041",
          forkConflictId: "conf_fork_01",
          checkpointRef: "chk_demo_app_0091"
        },
        {
          id: "sess_demo_03",
          title: "编写部署手册与跨端路径映射说明",
          workspaceId: "pinecone-docs",
          workspaceName: "pinecone-docs",
          deviceId: "dev_alice_android",
          deviceName: "alice-android",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          branch: "docs/path-ref",
          syncStage: "encrypted_durable",
          quality: "sealed",
          status: "ready",
          turnCount: 6,
          summary: "密文副本已持久落盘至 alice-nas 盲仓，已整理 PathRef 跨平台示例文档。",
          updatedAt: minAgo(41),
          canResumeLocally: true,
          latestSnapshotId: "snap_0040",
          checkpointRef: "chk_pinecone_0037"
        },
        {
          id: "sess_demo_04",
          title: "WSL2 增量索引构建脚本调试",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win_wsl",
          deviceName: "alice-win-wsl",
          adapterId: "demo-ide",
          agentLabel: "IdeAgent-B",
          branch: "fix/wsl-watch",
          syncStage: "received",
          quality: "partial",
          status: "blocked",
          turnCount: 4,
          summary: "已接收部分增量对象，仍有 2 个依赖块正在同步，暂不可本机原生续接但可预览 UHL 摘要。",
          updatedAt: minAgo(76),
          canResumeLocally: false,
          resumeBlockedReason: "对象闭包尚未完整（当前仅处于“已接收”阶段），缺少 2 个不可变对象。",
          checkpointRef: "chk_demo_app_0088"
        }
      ]
    },
    adapters: {
      mcpStatus: {
        ready: true,
        transport: "stdio",
        commandTemplate: "loom mcp --stdio",
        enabledTools: [
          "inspect_agent_dir",
          "get_adapter_schema",
          "dry_run_adapter",
          "propose_adapter"
        ],
        lastToolCallSummary: "propose_adapter · 4 分钟前 · 已创建待审草案 draft_mcp_01（未生效）"
      },
      adapters: [],
      drafts: [
        {
          draftId: "draft_mcp_01",
          adapterId: "demo-cli",
          planId: "plan_8a3f2c91",
          configDigest: "sha256:128f7073a32e6f5bb53c66f1523a4cd4fa1a17fcfd4c810c0aa1a4ec3230616f",
          baseRevision: null,
          proposedBy: "mcp-propose",
          blocks: ["TextLogBlock", "AgentGraphBlock", "UhlHandoffBlock"],
          allowedSelectors: [
            "agentdata/sessions/*.jsonl",
            "fields: /record_id, /session_id, /role, /message/text, /observed_at"
          ],
          deniedCategories: [
            "platform_login（已自动拦截 auth/session 凭据文件）",
            "sqlite_live_wal（禁止直读活跃 WAL/SHM）"
          ],
          expiresAt: new Date(Date.now() + 25 * 60_000).toISOString(),
          configYaml: [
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
            "    maxRecordBytes: 32768",
            "  retain:",
            "    rollbackSnapshots: 10",
            "  graphEnabled: true",
            "  handoffEnabled: true"
          ].join("\n"),
          changes: [
            { pointer: "/roots/agentdata", action: "add", risk: "capture_scope" },
            { pointer: "/sources/session-log", action: "add", risk: "capture_scope" },
            { pointer: "/options/capture/maxRecordBytes", action: "add", risk: "ordinary" },
            { pointer: "/options/retain/rollbackSnapshots", action: "add", risk: "ordinary" }
          ]
        }
      ]
    },
    workspaces: {
      workspaces: [
        {
          id: "demo-app",
          name: "demo-app",
          rootId: "demo-app",
          defaultBranch: "main",
          lastCheckpointAt: minAgo(2),
          mappings: [
            {
              deviceId: "dev_alice_mac",
              deviceName: "alice-mac",
              platform: "macos",
              physicalRoot: "/Users/alice/projects/demo-app",
              verified: true
            },
            {
              deviceId: "dev_alice_win",
              deviceName: "alice-win",
              platform: "windows",
              physicalRoot: "D:\\work\\demo-app",
              verified: true
            },
            {
              deviceId: "dev_alice_win_wsl",
              deviceName: "alice-win-wsl",
              platform: "wsl2",
              physicalRoot: "/home/alice/projects/demo-app",
              verified: true,
              wslBridgeHint: "WSL2 独立 Linux 节点：优先保存在发行版文件系统，避免跨 9P 扫描 /mnt/d"
            },
            {
              deviceId: "dev_alice_android",
              deviceName: "alice-android",
              platform: "android-apk",
              physicalRoot: "SAF://documents/demo-app",
              verified: true
            }
          ],
          environments: [
            {
              id: "env_uv_demo",
              toolchain: "Python / uv",
              manifestPath: "uv.lock (Python 3.12)",
              expectedFingerprint: "sha256:4a92bc81e3f0192d0044b621a9e77c12d84f01ab3e1123cd4412aa00ff119022",
              localStatus: "matched",
              commandPreview: "uv sync --frozen"
            },
            {
              id: "env_pnpm_demo",
              toolchain: "Node / pnpm",
              manifestPath: "pnpm-lock.yaml (Node 22)",
              expectedFingerprint: "sha256:9c71ee204b120088ab12cc44009911ff8822aa33bb44cc55dd66ee77ff880011",
              localStatus: "missing",
              commandPreview: "pnpm install --frozen-lockfile"
            },
            {
              id: "env_mise_demo",
              toolchain: "Tool Runtime / mise",
              manifestPath: "mise.toml",
              expectedFingerprint: "sha256:71aa992200ccbb4411223344556677889900aabbccddeeff1122334455667788",
              localStatus: "drifted",
              commandPreview: "mise install"
            },
            {
              id: "env_devc_demo",
              toolchain: "DevContainer",
              manifestPath: ".devcontainer/devcontainer.json",
              expectedFingerprint: "sha256:33001122aabbccdd445566778899aabbccddeeff00112233445566778899aabb",
              localStatus: "optional",
              commandPreview: "devcontainer up --workspace-folder ."
            }
          ]
        },
        {
          id: "pinecone-docs",
          name: "pinecone-docs",
          rootId: "pinecone-docs",
          defaultBranch: "main",
          lastCheckpointAt: minAgo(41),
          mappings: [
            {
              deviceId: "dev_alice_mac",
              deviceName: "alice-mac",
              platform: "macos",
              physicalRoot: "/Users/alice/docs/pinecone-docs",
              verified: true
            },
            {
              deviceId: "dev_alice_win",
              deviceName: "alice-win",
              platform: "windows",
              physicalRoot: "D:\\work\\pinecone-docs",
              verified: true
            },
            {
              deviceId: "dev_alice_nas",
              deviceName: "alice-nas",
              platform: "linux",
              physicalRoot: "/srv/loom-blind-vault/pinecone-docs",
              verified: true
            }
          ],
          environments: [
            {
              id: "env_pnpm_docs",
              toolchain: "Node / pnpm",
              manifestPath: "pnpm-lock.yaml",
              expectedFingerprint: "sha256:55aa11bb22cc33dd44ee55ff6600771188229933aa44bb55cc66dd77ee88ff99",
              localStatus: "matched",
              commandPreview: "pnpm install --frozen-lockfile"
            }
          ]
        }
      ],
      globalAssets: [
        {
          id: "asset_skills_01",
          name: "shared-coding-skills",
          category: "Skills",
          version: "v14",
          syncScope: "alice-mac · alice-win · alice-win-wsl",
          rolePermission: "Owner",
          status: "synced",
          itemCount: 12,
          containsScripts: true
        },
        {
          id: "asset_rules_01",
          name: "rust-review-rules",
          category: "Rules",
          version: "v6",
          syncScope: "alice-mac · alice-win",
          rolePermission: "Owner",
          status: "synced",
          itemCount: 7,
          containsScripts: false
        },
        {
          id: "asset_prompt_01",
          name: "handoff-prompt-templates",
          category: "Prompt",
          version: "v3",
          syncScope: "全网 4 台已授权设备",
          rolePermission: "Owner",
          status: "synced",
          itemCount: 5,
          containsScripts: false
        }
      ],
      dailyTimeline: [
        {
          id: "tl_01",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          agentLabel: "CodeAgent-A",
          dateKey: "today",
          displayTime: "14:22",
          summary: "完成路由权限中间件拆分与 18 条合成单元测试，生成已封存 Checkpoint。",
          turnCount: 14
        },
        {
          id: "tl_02",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          agentLabel: "IdeAgent-B",
          dateKey: "today",
          displayTime: "13:05",
          summary: "优化缓存失效链路，与 alice-win 形成离线并发分叉，等待双轨对比裁决。",
          turnCount: 9,
          syncGapNote: "存在 1 处未合并离线分叉（FORKED）"
        },
        {
          id: "tl_03",
          workspaceId: "pinecone-docs",
          workspaceName: "pinecone-docs",
          deviceId: "dev_alice_android",
          deviceName: "alice-android",
          agentLabel: "CodeAgent-A",
          dateKey: "today",
          displayTime: "11:40",
          summary: "通过移动端复制 UHL 接力卡并校对跨平台 PathRef 映射规范。",
          turnCount: 4
        },
        {
          id: "tl_04",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win_wsl",
          deviceName: "alice-win-wsl",
          agentLabel: "IdeAgent-B",
          dateKey: "yesterday",
          displayTime: "21:15",
          summary: "验证 WSL2 本地文件监控路径剪枝规则，排除 node_modules 与 target。",
          turnCount: 6,
          syncGapNote: "尚有 2 个对象未完成闭包校验"
        }
      ],
      unsyncedGaps: [
        {
          workspaceId: "demo-app",
          deviceName: "alice-win-wsl",
          detail: "2 个增量对象处于已接收状态，尚未完成授权闭包校验。"
        },
        {
          workspaceId: "demo-app",
          deviceName: "alice-mac ↔ alice-win",
          detail: "分支 feat/cache-guard 存在离线并发分叉，尚未合并或选定基线。"
        }
      ],
      nonCausalTimeNotice: "说明：日报与时间线时间戳仅用于人类阅读排序，不参与任何同步因果判定或冲突覆盖裁决。"
    },
    conflicts: {
      conflicts: [
        {
          id: "conf_fork_01",
          kind: "session_fork",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          agentLabel: "IdeAgent-B",
          branch: "feat/cache-guard",
          status: "open",
          commonAncestor: {
            turnNumber: 12,
            summary: "完成 CacheGuard Trait 接口定义与只读索引契约评审",
            checkpointRef: "chk_demo_app_0089"
          },
          branchA: {
            deviceId: "dev_alice_mac",
            deviceName: "alice-mac",
            label: "分支 A · alice-mac (2 轮)",
            turns: [
              {
                turnNumber: 13,
                turnId: "turn_a_13",
                promptSummary: "优化本地缓存按 epoch 失效的惰性清理逻辑",
                toolsUsed: ["read_file(cache.rs)", "edit(cache.rs)"],
                artifactDelta: "+42 / -8 行 · src/cache.rs",
                observedAt: minAgo(28)
              },
              {
                turnNumber: 14,
                turnId: "turn_a_14",
                promptSummary: "补充缓存失效后的索引重建降级断言",
                toolsUsed: ["edit(cache.rs)", "run_tests"],
                artifactDelta: "+24 / -2 行 · src/cache.rs",
                observedAt: minAgo(21)
              }
            ]
          },
          branchB: {
            deviceId: "dev_alice_win",
            deviceName: "alice-win",
            label: "分支 B · alice-win (2 轮)",
            turns: [
              {
                turnNumber: 13,
                turnId: "turn_b_13",
                promptSummary: "针对 Windows 文件锁场景补充并发读写边界测试",
                toolsUsed: ["read_file(cache.rs)", "edit(cache_test.rs)"],
                artifactDelta: "+88 / -0 行 · tests/cache_test.rs",
                observedAt: minAgo(25)
              },
              {
                turnNumber: 14,
                turnId: "turn_b_14",
                promptSummary: "增加 Restart Manager 占用诊断用例并验证回退队列",
                toolsUsed: ["edit(cache_test.rs)", "run_tests"],
                artifactDelta: "+37 / -4 行 · tests/cache_test.rs",
                observedAt: minAgo(18)
              }
            ]
          },
          fileDiff: {
            pathRef: "demo-app/src/cache_guard.ts",
            caseCollision: false,
            leftCode: [
              "export function invalidateByEpoch(epoch: number, current: number): boolean {",
              "  if (epoch < current) {",
              "    return true;",
              "  }",
              "  return false;",
              "}"
            ].join("\n"),
            rightCode: [
              "export function invalidateByEpoch(epoch: number, current: number, locked: boolean): boolean {",
              "  if (locked) {",
              "    return false;",
              "  }",
              "  return epoch < current;",
              "}"
            ].join("\n")
          },
          configConflict: {
            leftYaml: [
              "version: 1",
              "kind: Settings",
              "scope: workspace",
              "workspaceId: demo-app",
              "adapterId: demo-ide",
              "options:",
              "  capture:",
              "    maxRecordBytes: 32768",
              "  retain:",
              "    rollbackSnapshots: 10"
            ].join("\n"),
            rightYaml: [
              "version: 1",
              "kind: Settings",
              "scope: workspace",
              "workspaceId: demo-app",
              "adapterId: demo-ide",
              "options:",
              "  capture:",
              "    maxRecordBytes: 65536",
              "  retain:",
              "    rollbackSnapshots: 12"
            ].join("\n")
          }
        }
      ],
      rollbackRetention: {
        keepLatestSnapshots: 10,
        minAllowed: 1,
        maxAllowed: 50
      },
      snapshots: [
        {
          snapshotId: "snap_0042",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          triggerReason: "写前自动静默快照（快进应用）",
          sizeBytes: 1_890_000,
          createdAt: minAgo(5),
          epoch: 4,
          restorable: true
        },
        {
          snapshotId: "snap_0041",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          adapterId: "demo-ide",
          agentLabel: "IdeAgent-B",
          triggerReason: "写前自动静默快照（队列退出应用）",
          sizeBytes: 2_480_000,
          createdAt: minAgo(32),
          epoch: 4,
          restorable: true
        },
        {
          snapshotId: "snap_0040",
          workspaceId: "pinecone-docs",
          workspaceName: "pinecone-docs",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          triggerReason: "写前自动静默快照（资产同步）",
          sizeBytes: 960_000,
          createdAt: minAgo(95),
          epoch: 3,
          restorable: true
        }
      ],
      diskUsageByDevice: [
        {
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          sessionsMB: 184,
          attachmentsMB: 92,
          snapshotsMB: 54,
          cacheMB: 38
        },
        {
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          sessionsMB: 265,
          attachmentsMB: 148,
          snapshotsMB: 72,
          cacheMB: 51
        },
        {
          deviceId: "dev_alice_nas",
          deviceName: "alice-nas (盲仓)",
          sessionsMB: 410,
          attachmentsMB: 220,
          snapshotsMB: 0,
          cacheMB: 24
        },
        {
          deviceId: "dev_alice_android",
          deviceName: "alice-android",
          sessionsMB: 42,
          attachmentsMB: 18,
          snapshotsMB: 12,
          cacheMB: 14
        }
      ],
      cleanupCandidates: [
        {
          id: "clean_01",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          category: "old_sessions",
          title: "超过 30 天未活跃的旧会话日志（42 条）",
          itemCount: 42,
          sizeMB: 186,
          inactiveDays: 38,
          soleUnsyncedCopy: false,
          canArchiveToUhl: true
        },
        {
          id: "clean_02",
          workspaceId: "pinecone-docs",
          workspaceName: "pinecone-docs",
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          category: "large_attachments",
          title: "历史设计截图大附件（19 份，已同步至盲仓）",
          itemCount: 19,
          sizeMB: 94,
          inactiveDays: 45,
          soleUnsyncedCopy: false,
          canArchiveToUhl: true
        },
        {
          id: "clean_03",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          category: "expired_snapshots",
          title: "旧版本派生索引临时缓存",
          itemCount: 6,
          sizeMB: 38,
          inactiveDays: 14,
          soleUnsyncedCopy: false,
          canArchiveToUhl: false
        },
        {
          id: "clean_04",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          deviceId: "dev_alice_win_wsl",
          deviceName: "alice-win-wsl",
          category: "old_sessions",
          title: "未同步完成的本地唯一会话副本（受保护）",
          itemCount: 2,
          sizeMB: 27,
          inactiveDays: 3,
          soleUnsyncedCopy: true,
          canArchiveToUhl: false
        }
      ]
    },
    network: {
      trustDomainId: "domain_alice_lab_01",
      adminRootFingerprint: "ROOT-9F4C-81B2-E73A-04D1",
      policyHeadDigest: "sha256:6b21a9f0c812e441098a3b2c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f70",
      policyEpoch: 4,
      policyFrozen: false,
      adminVaultState: "unlocked_keychain",
      keychainBackendLabel: "macOS 本地 Keychain（非 iCloud 同步）",
      envSecretChannelEnabled: false,
      workspaces: [
        { id: "demo-app", name: "demo-app" },
        { id: "pinecone-docs", name: "pinecone-docs" }
      ],
      devices: [
        {
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          platform: "macos",
          online: true,
          isLocal: true,
          isAdminDevice: true,
          keychainTrusted: true,
          spkiFingerprint: "SPKI-4A12-90FE-33BC-81D0",
          endpointHint: "198.51.100.10:18791",
          latencyMs: 0.4,
          transportMode: "direct-lan-quic",
          workspaceRoles: {
            "demo-app": "Owner",
            "pinecone-docs": "Owner"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: true,
              allowedKeys: ["DEMO_API_BASE", "MCP_LOCAL_TOKEN"],
              purpose: "主力开发机本地联调"
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            }
          },
          revoked: false
        },
        {
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          platform: "windows",
          online: true,
          isLocal: false,
          isAdminDevice: false,
          keychainTrusted: false,
          spkiFingerprint: "SPKI-7C84-11DA-55E2-9B44",
          endpointHint: "198.51.100.22:18791",
          latencyMs: 1.3,
          transportMode: "direct-lan-quic",
          workspaceRoles: {
            "demo-app": "Member",
            "pinecone-docs": "Viewer"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: false,
              allowedKeys: ["DEMO_API_BASE"],
              purpose: "Windows 测试机按需联调"
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            }
          },
          revoked: false
        },
        {
          deviceId: "dev_alice_win_wsl",
          deviceName: "alice-win-wsl",
          platform: "wsl2",
          parentDeviceId: "dev_alice_win",
          online: true,
          isLocal: false,
          isAdminDevice: false,
          keychainTrusted: false,
          spkiFingerprint: "SPKI-2E61-88CB-10AF-6C39",
          endpointHint: "198.51.100.23:18791",
          latencyMs: 2.1,
          transportMode: "direct-lan-quic",
          workspaceRoles: {
            "demo-app": "Member",
            "pinecone-docs": "None"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            }
          },
          revoked: false
        },
        {
          deviceId: "dev_alice_nas",
          deviceName: "alice-nas",
          platform: "linux",
          online: true,
          isLocal: false,
          isAdminDevice: false,
          keychainTrusted: false,
          spkiFingerprint: "SPKI-8B03-44FA-77C1-2D18",
          endpointHint: "198.51.100.50:22000",
          latencyMs: 1.8,
          transportMode: "sidecar-ciphertext",
          workspaceRoles: {
            "demo-app": "BlindVault",
            "pinecone-docs": "BlindVault"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: false,
              allowedKeys: [],
              purpose: "BlindVault 永不接收明文秘密"
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: "BlindVault 永不接收明文秘密"
            }
          },
          revoked: false
        },
        {
          deviceId: "dev_alice_android",
          deviceName: "alice-android",
          platform: "android-apk",
          online: true,
          isLocal: false,
          isAdminDevice: true,
          keychainTrusted: true,
          spkiFingerprint: "SPKI-5D91-22AC-90E4-1F73",
          endpointHint: "198.51.100.64:18791",
          latencyMs: 6.4,
          transportMode: "anchor-relay",
          workspaceRoles: {
            "demo-app": "Viewer",
            "pinecone-docs": "Owner"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            }
          },
          revoked: false
        },
        {
          deviceId: "dev_alice_termux",
          deviceName: "alice-android-termux",
          platform: "android-termux",
          parentDeviceId: "dev_alice_android",
          online: false,
          isLocal: false,
          isAdminDevice: false,
          keychainTrusted: false,
          spkiFingerprint: "SPKI-91C4-66B0-3E28-7A05",
          endpointHint: "本机独立 Termux 沙箱（未配对）",
          latencyMs: null,
          transportMode: "local-sandbox",
          workspaceRoles: {
            "demo-app": "None",
            "pinecone-docs": "None"
          },
          envSecretAccess: {
            "demo-app": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            },
            "pinecone-docs": {
              enabled: false,
              allowedKeys: [],
              purpose: ""
            }
          },
          revoked: false
        }
      ],
      edges: [
        {
          id: "e_mac_win",
          source: "dev_alice_mac",
          target: "dev_alice_win",
          protocolLabel: "LAN QUIC · 1.3ms",
          state: "direct",
          latencyMs: 1.3
        },
        {
          id: "e_mac_nas",
          source: "dev_alice_mac",
          target: "dev_alice_nas",
          protocolLabel: "Sidecar 密文仓 · 1.8ms",
          state: "sidecar",
          latencyMs: 1.8
        },
        {
          id: "e_win_wsl",
          source: "dev_alice_win",
          target: "dev_alice_win_wsl",
          protocolLabel: "WSL2 宿主静态端点 · 0.8ms",
          state: "direct",
          latencyMs: 0.8
        },
        {
          id: "e_mac_android",
          source: "dev_alice_mac",
          target: "dev_alice_android",
          protocolLabel: "LAN / 锚点按需 · 6.4ms",
          state: "anchor",
          latencyMs: 6.4
        },
        {
          id: "e_android_termux",
          source: "dev_alice_android",
          target: "dev_alice_termux",
          protocolLabel: "独立沙箱 · 需单独配对",
          state: "offline",
          latencyMs: null
        }
      ],
      diagnosticTargetDeviceId: "dev_alice_win",
      diagnosticSteps: [
        {
          step: 1,
          layerName: "L1 · 本机授权策略与接口边界",
          plane: "both",
          verdict: "detected_ok",
          evidence: "目标设备 dev_alice_win 已登记在当前 epoch=4 策略内，仅探测已批准接口 en0，未扫描子网。",
          observedAt: nowIso
        },
        {
          step: 2,
          layerName: "L2 · 发现与静态地址候选",
          plane: "control",
          verdict: "detected_ok",
          evidence: "命中已批准静态端点 198.51.100.22:18791 与 mDNS 候选记录。",
          observedAt: nowIso
        },
        {
          step: 3,
          layerName: "L3 · DNS 与代理 FakeIP/TUN 识别",
          plane: "control",
          verdict: "suspected_blocked",
          evidence: "检测到代理 TUN 接口 utun4 与 FakeIP 段（198.18.0.0/15）接管特征：alice-win.local 解析结果与局域网 mDNS 真实地址不一致。",
          observedAt: nowIso,
          bypassSuggestion: "请勿新建第二张 TUN 或开放整段私网。在自有代理配置（Mihomo fake-ip-filter / Surge always-real-ip）中仅为 alice-win.local 添加 DNS 例外，并在 route-exclude-address 中放行 198.51.100.22/32。"
        },
        {
          step: 4,
          layerName: "L4 · 有效路由与出口接口",
          plane: "both",
          verdict: "detected_ok",
          evidence: "静态 IP 候选直走 en0 局域网路由，未绕行默认公网出口。",
          observedAt: nowIso
        },
        {
          step: 5,
          layerName: "L5 · 传输层 TCP / 可选 UDP 连通性",
          plane: "control",
          verdict: "detected_ok",
          evidence: "TCP 18791 握手耗时 1.3ms，UDP QUIC 保活正常。",
          observedAt: nowIso
        },
        {
          step: 6,
          layerName: "L6 · TLS 1.3 与 SPKI 公钥固定验证",
          plane: "control",
          verdict: "detected_ok",
          evidence: "双向 TLS 1.3 握手通过，对端 SPKI 指纹匹配 SPKI-7C84-11DA-55E2-9B44。",
          observedAt: nowIso
        },
        {
          step: 7,
          layerName: "L7 · 工作区 RBAC 授权与 Sidecar 业务签收",
          plane: "data",
          verdict: "detected_ok",
          evidence: "demo-app 角色 Member 有效；Syncthing Sidecar 数据面最新对象签收正常（控制面与数据面已分别独立验证）。",
          observedAt: nowIso
        }
      ],
      termuxNode: {
        status: "unpaired",
        deviceId: "dev_alice_termux",
        fingerprint: "SPKI-91C4-66B0-3E28-7A05",
        abiLabel: "aarch64 · Android API 34 (NDK 单二进制)",
        sandboxIsolationNotice: "Termux 节点与本 Android APK 处于两个完全隔离的沙箱，拥有独立设备身份；APK 不会自动下放管理员权限或 Android Keystore 给 Termux，须核对指纹并逐工作区显式授权。",
        authorizedWorkspaces: {
          "demo-app": "None",
          "pinecone-docs": "None"
        }
      }
    },
    settings: {
      configFingerprint: "cfg_91b4e2a8",
      inspectContext: {
        deviceId: "dev_alice_mac",
        adapterId: "demo-cli",
        workspaceId: "demo-app"
      },
      provenance: [
        {
          pointer: "/apply/when_running",
          effective: "silent_queue",
          winner: "global",
          chain: [
            { layer: "default", value: "silent_queue" },
            { layer: "global", value: "silent_queue" }
          ],
          description: "目标 Agent 运行中时静默入队，退出并复验写屏障后自动应用。"
        },
        {
          pointer: "/retain/rollbackSnapshots",
          effective: 10,
          winner: "device",
          chain: [
            { layer: "default", value: 10 },
            { layer: "global", value: 10 },
            { layer: "device", value: 10 }
          ],
          description: "本机写前自动快照保留份数，按 FIFO 滚动清理。"
        },
        {
          pointer: "/capture/maxRecordBytes",
          effective: 32768,
          winner: "adapter",
          chain: [
            { layer: "default", value: 65536 },
            { layer: "adapter", value: 32768 }
          ],
          description: "单条文本日志记录的字节上限。"
        },
        {
          pointer: "/handoff/refine/enabled",
          effective: false,
          winner: "workspace",
          chain: [
            { layer: "default", value: false },
            { layer: "global", value: false },
            { layer: "workspace", value: false }
          ],
          description: "可选 OpenAI-Compatible 润色开关，默认关闭；开启云端地址须按工作区批准。"
        },
        {
          pointer: "/security/blockPlatformAuthState",
          effective: true,
          winner: "default",
          chain: [{ layer: "default", value: true }],
          restriction: "hard_deny",
          description: "平台登录态、OAuth/Cookie/凭据库硬拒绝离机，任何配置层级不可放宽。"
        },
        {
          pointer: "/security/requireWriteBarrier",
          effective: true,
          winner: "default",
          chain: [{ layer: "default", value: true }],
          restriction: "hard_deny",
          description: "禁止绕过进程与 OS 锁屏障写入第三方 Agent 目录。"
        },
        {
          pointer: "/capture/maxScanFiles",
          effective: 10000,
          winner: "global",
          chain: [
            { layer: "default", value: 10000 },
            { layer: "global", value: 10000 }
          ],
          restriction: "policy_cap",
          description: "本机策略上限约束单次目录扫描文件数。"
        }
      ],
      notificationTiers: {
        routineSyncAndQueue: "silent_log",
        forkAndValidation: "system_alert",
        policyFreezeAndRevoke: "system_alert"
      },
      triggers: [
        {
          id: "trg_01",
          enabled: true,
          eventTopic: "checkpoint.ready",
          allowedAction: "refresh_catalog_projection",
          description: "新封存检查点就绪时刷新本地 catalog.sqlite 索引投影。",
          throttleSeconds: 5
        },
        {
          id: "trg_02",
          enabled: true,
          eventTopic: "session.forked",
          allowedAction: "show_local_notification",
          description: "检测到离线并发分叉时发出非阻断本机提醒。",
          throttleSeconds: 30
        },
        {
          id: "trg_03",
          enabled: false,
          eventTopic: "day.boundary",
          allowedAction: "queue_local_daily_report",
          description: "跨日边界时排队生成纯本地确定性工作日报。",
          throttleSeconds: 300
        },
        {
          id: "trg_04",
          enabled: false,
          eventTopic: "adapter.draft.created",
          allowedAction: "show_local_notification",
          description: "MCP 提交待审配置草案时提醒人类复核。",
          throttleSeconds: 10
        }
      ],
      refiner: {
        enabled: false,
        baseUrl: "http://127.0.0.1:11434/v1",
        model: "local-summary-8b",
        destinationAlias: "local-ollama",
        isLoopback: true,
        apiKeyStoredInKeychain: false,
        approvedWorkspaceIds: ["demo-app"],
        requirePreviewBeforeSend: true
      },
      appearance: {
        theme: "system",
        closeWindowBehavior: "destroy_webview_keep_tray",
        linuxBrowserFallback: false
      },
      resources: {
        coreDaemonMiB: 31.4,
        coreDaemonCpuPct: 0.2,
        sidecarRunning: true,
        sidecarMiB: 118.6,
        sidecarCpuPct: 0.4,
        webviewTransientMiB: 136.0,
        catalogState: "ready",
        observedAt: nowIso
      }
    }
  };
}
