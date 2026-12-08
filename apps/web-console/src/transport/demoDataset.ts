import type {
  AdaptersResponse,
  ConflictsResponse,
  NetworkResponse,
  OverviewResponse,
  PeerSummary,
  SettingsResponse,
  SyncRoute,
  WorkspacesResponse
} from "../types/loom";

export interface DemoStoreSnapshot {
  overview: OverviewResponse;
  adapters: AdaptersResponse;
  workspaces: WorkspacesResponse;
  conflicts: ConflictsResponse;
  network: NetworkResponse;
  peers: PeerSummary[];
  routes: SyncRoute[];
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
      totalDevices: 5,
      activeForkCount: 1,
      pendingDraftCount: 0,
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
        coreDaemonMiB: 11.4,
        coreDaemonCpuPct: 0.2,
        sidecarRunning: false,
        sidecarMiB: 0,
        sidecarCpuPct: 0,
        webviewTransientMiB: 72.0,
        catalogState: "ready",
        observedAt: nowIso
      },
      sessions: [
        {
          id: "sess_demo_01",
          title: "拆分 API 路由边界并补充单元测试",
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
          summary: "已完成路由中间件拆分并新增 18 条单元测试，目标程序退出后会自动应用最新进度。",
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
          summary: "离线期间 alice-mac 与 alice-win 分别推进了缓存逻辑和测试，两边记录均已完整保留。",
          updatedAt: minAgo(18),
          canResumeLocally: false,
          resumeBlockedReason: "存在未处理的分叉，可先查看分叉或直接复制接力内容。",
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
          syncStage: "verified_applied",
          quality: "sealed",
          status: "ready",
          turnCount: 6,
          summary: "已同步至本机，整理了不同系统的项目路径映射示例文档。",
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
          summary: "已收到部分记录，仍有少量数据等待同步，目前可以先预览或复制摘要。",
          updatedAt: minAgo(76),
          canResumeLocally: false,
          resumeBlockedReason: "部分记录仍在同步中，点击「同步」可重新拉取。",
          checkpointRef: "chk_demo_app_0088"
        },
      {
        id: "sess_demo_standalone",
        title: "排查局域网端口与防火墙策略",
        workspaceId: "default-workspace",
        workspaceName: "",
        isStandalone: true,
        deviceId: "dev_alice_mac",
        deviceName: "alice-mac",
        adapterId: "demo-cli",
        agentLabel: "CodeAgent-A",
        branch: "",
        syncStage: "authorized_closure_ready",
        quality: "observed",
        status: "ready",
        turnCount: 6,
        summary: "完成了局域网端口连通性与本地防火墙规则核查，记录了跨路由排障步骤。",
        updatedAt: minAgo(9),
        canResumeLocally: true,
        checkpointRef: "cp_demo_standalone"
      }
      ]
    },
    adapters: {
      mcpStatus: {
        ready: true,
        transport: "stdio",
        commandTemplate: "loom mcp --mode adapter",
        enabledTools: [
          "inspect_agent_dir",
          "get_adapter_schema",
          "dry_run_adapter",
          "propose_adapter"
        ],
        lastToolCallSummary: null
      },
      adapters: [
        {
          id: "demo-cli",
          displayName: "demo-cli",
          revision: "rev_demo_cli_01",
          blocks: ["TextLogBlock", "AgentGraphBlock", "UhlHandoffBlock"],
          sourceCount: 1,
          state: "active",
          fingerprint: "sha256:128f7073a32e6f5bb53c66f1523a4cd4fa1a17fcfd4c810c0aa1a4ec3230616f",
          updatedAt: minAgo(12),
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
          ].join("\n")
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
          syncMode: "history_only",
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
              wslBridgeHint: "建议放在 WSL Linux 目录以获得更好性能"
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
            }
          ]
        },
        {
          id: "pinecone-docs",
          name: "pinecone-docs",
          rootId: "pinecone-docs",
          defaultBranch: "main",
          syncMode: "history_only",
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
          status: "synced",
          itemCount: 7,
          containsScripts: false
        },
        {
          id: "asset_prompt_01",
          name: "handoff-prompt-templates",
          category: "Prompt",
          version: "v3",
          syncScope: "所有已连接设备",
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
          summary: "完成路由中间件拆分与 18 条单元测试。",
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
          summary: "优化缓存失效逻辑，与 alice-win 产生 1 处分叉待处理。",
          turnCount: 9,
          syncGapNote: "存在 1 处分叉待处理"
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
          summary: "在手机端核对跨系统路径映射示例文档。",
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
          summary: "调试 WSL2 文件监听忽略规则，排除 node_modules 与 target。",
          turnCount: 6,
          syncGapNote: "尚有部分记录等待同步"
        }
      ],
      unsyncedGaps: [
        {
          workspaceId: "demo-app",
          deviceName: "alice-win-wsl",
          detail: "2 条增量记录等待同步。"
        }
      ],
      nonCausalTimeNotice: ""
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
            summary: "完成 CacheGuard 接口定义与评审",
            checkpointRef: "chk_demo_app_0089"
          },
          branchA: {
            deviceId: "dev_alice_mac",
            deviceName: "alice-mac",
            label: "alice-mac（2 轮）",
            turns: [
              {
                turnNumber: 13,
                turnId: "turn_a_13",
                promptSummary: "优化本地缓存按版本失效的惰性清理逻辑",
                toolsUsed: ["read_file(cache.rs)", "edit(cache.rs)"],
                artifactDelta: "+42 / -8 行 · src/cache.rs",
                observedAt: minAgo(28)
              },
              {
                turnNumber: 14,
                turnId: "turn_a_14",
                promptSummary: "补充缓存失效后的索引重建断言",
                toolsUsed: ["edit(cache.rs)", "run_tests"],
                artifactDelta: "+24 / -2 行 · src/cache.rs",
                observedAt: minAgo(21)
              }
            ]
          },
          branchB: {
            deviceId: "dev_alice_win",
            deviceName: "alice-win",
            label: "alice-win（2 轮）",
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
                promptSummary: "增加占用诊断用例并验证等待队列",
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
              "export function invalidateBySeq(seq: number, current: number): boolean {",
              "  if (seq < current) {",
              "    return true;",
              "  }",
              "  return false;",
              "}"
            ].join("\n"),
            rightCode: [
              "export function invalidateBySeq(seq: number, current: number, locked: boolean): boolean {",
              "  if (locked) {",
              "    return false;",
              "  }",
              "  return seq < current;",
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
        maxAllowed: 100
      },
      snapshots: [
        {
          snapshotId: "snap_0042",
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          adapterId: "demo-cli",
          agentLabel: "CodeAgent-A",
          triggerReason: "同步前自动备份",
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
          triggerReason: "应用前自动备份",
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
          triggerReason: "同步前自动备份",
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
          title: "30 天前旧会话记录（42 条）",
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
          title: "历史截图附件（19 份）",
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
          title: "旧版临时缓存",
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
          title: "未同步的本地记录（2 条）",
          itemCount: 2,
          sizeMB: 27,
          inactiveDays: 3,
          soleUnsyncedCopy: true,
          canArchiveToUhl: false
        }
      ]
    },
    peers: [
      {
        id: "dev_alice_win",
        name: "alice-win",
        baseUrl: "http://198.51.100.22:18790",
        platform: "windows",
        online: true,
        latencyMs: 1,
        pulledBundles: 12,
        pushedBundles: 14,
        lastError: null,
        addedAt: minAgo(180)
      },
      {
        id: "dev_alice_win_wsl",
        name: "alice-win-wsl",
        baseUrl: "http://198.51.100.23:18790",
        platform: "wsl2",
        online: true,
        latencyMs: 2,
        pulledBundles: 5,
        pushedBundles: 6,
        lastError: null,
        addedAt: minAgo(120)
      },
      {
        id: "dev_alice_android",
        name: "alice-android",
        baseUrl: "http://198.51.100.64:18790",
        platform: "android-apk",
        online: true,
        latencyMs: 6,
        pulledBundles: 3,
        pushedBundles: 4,
        lastError: null,
        addedAt: minAgo(60)
      },
      {
        id: "dev_alice_termux",
        name: "alice-android-termux",
        baseUrl: "http://198.51.100.65:18790",
        platform: "android-termux",
        online: false,
        latencyMs: null,
        pulledBundles: 0,
        pushedBundles: 0,
        lastError: "服务未启动",
        addedAt: minAgo(30)
      }
    ],
    network: {
      localDeviceId: "dev_alice_mac",
      localDeviceName: "alice-mac",
      localListenAddr: "http://198.51.100.10:18790",
      devices: [
        {
          deviceId: "dev_alice_mac",
          deviceName: "alice-mac",
          platform: "macos",
          online: true,
          isLocal: true,
          endpointHint: "http://198.51.100.10:18790",
          latencyMs: 0,
          transportMode: "direct-lan-http"
        },
        {
          deviceId: "dev_alice_win",
          deviceName: "alice-win",
          platform: "windows",
          online: true,
          isLocal: false,
          endpointHint: "http://198.51.100.22:18790",
          latencyMs: 1,
          transportMode: "direct-lan-http"
        },
        {
          deviceId: "dev_alice_win_wsl",
          deviceName: "alice-win-wsl",
          platform: "wsl2",
          online: true,
          isLocal: false,
          endpointHint: "http://198.51.100.23:18790",
          latencyMs: 2,
          transportMode: "direct-lan-http"
        },
        {
          deviceId: "dev_alice_android",
          deviceName: "alice-android",
          platform: "android-apk",
          online: true,
          isLocal: false,
          endpointHint: "http://198.51.100.64:18790",
          latencyMs: 6,
          transportMode: "direct-lan-http"
        },
        {
          deviceId: "dev_alice_termux",
          deviceName: "alice-android-termux",
          platform: "android-termux",
          online: false,
          isLocal: false,
          endpointHint: "http://198.51.100.65:18790",
          latencyMs: null,
          transportMode: "offline"
        }
      ],
      edges: [
        {
          id: "edge-dev_alice_win",
          source: "dev_alice_mac",
          target: "dev_alice_win",
          protocolLabel: "直连",
          state: "direct",
          latencyMs: 1
        },
        {
          id: "edge-dev_alice_win_wsl",
          source: "dev_alice_mac",
          target: "dev_alice_win_wsl",
          protocolLabel: "直连",
          state: "direct",
          latencyMs: 2
        },
        {
          id: "edge-dev_alice_android",
          source: "dev_alice_mac",
          target: "dev_alice_android",
          protocolLabel: "直连",
          state: "direct",
          latencyMs: 6
        },
        {
          id: "edge-dev_alice_termux",
          source: "dev_alice_mac",
          target: "dev_alice_termux",
          protocolLabel: "离线",
          state: "offline",
          latencyMs: null
        }
      ],
      diagnosticTarget: "http://198.51.100.22:18790",
      diagnosticSteps: [
        {
          step: 1,
          layerName: "地址检查",
          status: "ok",
          detail: "目标地址 198.51.100.22 可直连。",
          suggestion: null,
          observedAt: nowIso
        },
        {
          step: 2,
          layerName: "端口连通性",
          status: "ok",
          detail: "连接 198.51.100.22:18790 成功，耗时 1 ms。",
          suggestion: null,
          observedAt: nowIso
        }
      ]
    },
    settings: {
      configFingerprint: "local-direct",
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
          description: "目标程序运行时等待退出再应用"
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
          description: "本机保留的快照份数"
        },
        {
          pointer: "/capture/maxRecordBytes",
          effective: 32768,
          winner: "adapter",
          chain: [
            { layer: "default", value: 65536 },
            { layer: "adapter", value: 32768 }
          ],
          description: "单条记录体积上限"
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
          description: "摘要模型开关"
        },
        {
          pointer: "/security/blockPlatformAuthState",
          effective: true,
          winner: "default",
          chain: [{ layer: "default", value: true }],
          restriction: "hard_deny",
          description: "跳过登录凭据与 Cookie"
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
          description: "单次扫描文件数上限"
        }
      ],
      notificationTiers: {
        routineSyncAndQueue: "silent_log",
        forkAndValidation: "tray_badge"
      },
      triggers: [
        {
          id: "trg_01",
          enabled: true,
          eventTopic: "sync.progress",
          allowedAction: "refresh_catalog_projection",
          description: "同步完成后自动刷新列表",
          throttleSeconds: 5
        },
        {
          id: "trg_02",
          enabled: true,
          eventTopic: "session.forked",
          allowedAction: "show_local_notification",
          description: "发现会话分叉时提醒",
          throttleSeconds: 30
        },
        {
          id: "trg_03",
          enabled: false,
          eventTopic: "day.boundary",
          allowedAction: "queue_local_daily_report",
          description: "每日自动整理工作进度",
          throttleSeconds: 300
        }
      ],
      refiner: {
        enabled: false,
        baseUrl: "http://127.0.0.1:11434/v1",
        model: "local-summary-8b",
        destinationAlias: "local-ollama",
        isLoopback: true,
        approvedWorkspaceIds: ["demo-app"],
        requirePreviewBeforeSend: true
      },
      appearance: {
        theme: "system",
        closeWindowBehavior: "destroy_webview_keep_tray",
        linuxBrowserFallback: false
      },
      syncIntervalSecs: 30,
      resources: {
        coreDaemonMiB: 11.4,
        coreDaemonCpuPct: 0.2,
        sidecarRunning: false,
        sidecarMiB: 0,
        sidecarCpuPct: 0,
        webviewTransientMiB: 72.0,
        catalogState: "ready",
        observedAt: nowIso
      }
    },
    routes: [
      {
        routeId: "route_demo_01",
        name: null,
        deleted: false,
        source: {
          deviceId: "dev_alice_mac",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: ["demo-app"],
          includeStandalone: false,
          includeSessions: []
        },
        target: {
          deviceId: "dev_alice_win",
          targetKind: "adapter",
          targetAdapterId: "demo-cli",
          workspaceMode: "auto_match",
          targetWorkspaceId: null,
          targetWorkspacePath: null,
          newWorkspaceName: null
        },
        direction: "bidirectional",
        writeMode: "overwrite",
        overwriteStrategy: "baseline_device",
        baselineDeviceId: "dev_alice_mac",
        aiConsolidateMode: "discuss_first",
        missingWorkspaceAction: "wait_mapping",
        stamp: {
          updatedAtMs: Date.now() - 12 * 60_000,
          revision: 2,
          updatedBy: "dev_alice_mac",
          updatedByName: "alice-mac"
        }
      },
      {
        routeId: "route_demo_02",
        name: null,
        deleted: false,
        source: {
          deviceId: "dev_alice_mac",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: ["demo-app"],
          includeStandalone: false,
          includeSessions: []
        },
        target: {
          deviceId: "dev_alice_mac",
          targetKind: "adapter",
          targetAdapterId: "demo-ide",
          workspaceMode: "new_dir",
          targetWorkspaceId: null,
          targetWorkspacePath: "/Users/alice/projects",
          newWorkspaceName: "demo-app-ide"
        },
        direction: "one_way",
        writeMode: "new_copy",
        overwriteStrategy: "ai_consolidate",
        baselineDeviceId: null,
        aiConsolidateMode: "discuss_first",
        missingWorkspaceAction: "write_handoff",
        stamp: {
          updatedAtMs: Date.now() - 6 * 60_000,
          revision: 1,
          updatedBy: "dev_alice_mac",
          updatedByName: "alice-mac"
        }
      },
      {
        routeId: "route_demo_03",
        name: null,
        deleted: false,
        source: {
          deviceId: "dev_alice_mac",
          adapterId: "demo-cli",
          scopeMode: "all",
          includeWorkspaces: [],
          includeStandalone: true,
          includeSessions: []
        },
        target: {
          deviceId: "dev_alice_android",
          targetKind: "library",
          targetAdapterId: null,
          workspaceMode: "standalone",
          targetWorkspaceId: null,
          targetWorkspacePath: null,
          newWorkspaceName: null
        },
        direction: "one_way",
        writeMode: "library_only",
        overwriteStrategy: "baseline_device",
        baselineDeviceId: null,
        aiConsolidateMode: "discuss_first",
        missingWorkspaceAction: "write_handoff",
        stamp: {
          updatedAtMs: Date.now() - 3 * 60_000,
          revision: 1,
          updatedBy: "dev_alice_mac",
          updatedByName: "alice-mac"
        }
      }
    ]
  };
}
