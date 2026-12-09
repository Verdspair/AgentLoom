# 路线图与验收

本文记录当前已落地的里程碑与后续规划；高风险操作与真实本机 Agent 数据接入需经用户确认后执行。

## 已完成里程碑

- **阶段 0–1：核心 4-Crate 引擎与零预设适配**
  - 完成 `loom-adapter`、`loom-core`、`loom-net`、`loom-bin` 四个高内聚 Rust Crate 与 `scripts/repo_check.py` 零注释/零隐私门禁。
  - 落地 [ADR-0003](adr/0003-radical-simplicity-no-keys-no-admin.md) 去中心化与大道至简架构：移除管理员密钥、助记词、RBAC 与 Syncthing 外部依赖，转为直接局域网 HTTP/JSON 对等同步（零 SSH）。
- **阶段 2：桌面一体化启动器、「同版本即装即通 + 跨版本兼容」与多跳去中心化**
  - 统一根目录 Rust + pnpm + Tauri 2 Monorepo 与 GitHub Actions Linux CI（全绿通过）。
  - 完成 macOS（`AgentLoom.app` / `.dmg`）与 Windows 11（`AgentLoom.exe` + `loom.exe`）一体化启动器，采用 M1「双丝入梭」全平台品牌图标，默认启用真实局域网 IP 识别、mDNS 发现与内嵌静态 WebUI。
  - 完成 `/api/v1/peer/info` 跨版本协议协商、3 节点多跳去中心化 Gossip 扩散（`outbox` + `inbox`）、首页自动发现一键连、对等脱敏 Adapter 规则一键复用、手机接入离线 SVG 二维码以及桌面原生文件夹选择弹窗。
- **阶段 3：安全可选写回、全场景通用网络与三端官方安装器**
  - 完成 `loom-core::materialize` 透明 JSONL 写回、跨系统路径改写、写前 `RollbackVault` 快照精准还原、多工作区同步路由、`settings.json` 持久化与真实磁盘占用统计。
  - 完成全场景 3 层发现引擎（UDP 18791 局域网定向广播 + 修复后 mDNS + 有界物理/可达上级 `/24` 探测带 TUN 劫持保护）、容器/虚网卡过滤与 Mesh VPN 覆盖网次选、非对称 NAT 双向在线感知、按持久 `deviceId` 的 DHCP 自动漫游自愈，以及域名/IP/AP 隔离诊断。
  - 完成官方跨平台安装器流水线（`.github/workflows/release.yml`）：macOS `.dmg`（已实机挂载安装至 `/Applications/AgentLoom.app` 验通）、Windows 中英自适应 NSIS `Setup.exe`（桌面与开始菜单快捷方式 + PowerShell 幂等程序绑定仅局域网 `TCP 18790` / `UDP 18791` / `UDP 5353` 防火墙钩子与卸载清理）、Linux `.deb` / `.AppImage`。
- **阶段 4：全客户端原生适配、中英双语与扁平化交互体验**
  - 正式版彻底移除静默回退假演示数据逻辑（仅显式 `forceDemo` / `?demo=1` 启用），拉顺前后端 RPC 与探测超时层级，新增诚实断连状态与重试机制。
  - 所有客户端收敛为 4 栏扁平导航（`会话` / `设备` / `同步内容` / `设置`，最多 1 层子视图）：会话页默认按「应用 → 工作区 / 独立会话 → 会话」三级树展示（支持按应用/按项目/按时间切换、归属面包屑、桌面端键盘导航与移动端全屏二级详情），顶部支持 `+ 添加` 直达向导；设备页合并为单页原地诊断 + 右上角「拓扑视图」与「手机扫码」；同步内容页升级为 2 步人性化向导（点击后通用结构寻找本机 AI 应用或选目录 → 镜像树形勾选「全部会话」或指定工作区/独立会话，采集层精准过滤），并支持随时调整同步范围；设置页按客户端形态裁剪为「常规 / 存储与安全」2 页；全站含桌面托盘菜单、诊断结果、相对时间、AI 提示词与本地 YAML 校验均实现纯原生 `zh-CN` / `en` 双语与不透明 `InfoTooltip`。

- **阶段 5：以 AI 应用与路线为中心的 LWW 同步编排（Sync Routes）、多端校准与非对称 NAT 支持**
  - 完善 `loom-core::policy`（`MeshPolicyStore`、`PairSyncPolicy`、`DirectedFlowRule`、`DeliveryPolicy` 与 `LwwStamp`，并新增以 AI 应用为中心的 `SyncRoute` / `RouteSource` / `RouteTarget` / `ResolvedRouteDelivery`，支持一对多扇出、同设备跨应用路线、跨应用安全接力与 AI 整理、`new_dir` 新建目标工作区及软删除墓碑），并通过 `PeerInfo.policyDigest` 实现平时 0 额外请求、变更即时 LWW 收敛。
  - 新增 Git `origin` 脱敏指纹自动跨目录合并（`session_meta.rs`）、优先级目录发现（`local_preview.rs` 经 `dir_priority_rank` 优先扫描 `sessions`/`projects` 等高信号目录、`is_noise_directory` 跳过虚拟环境与缓存产物、`tightest_common_dir` 收敛路径并排除凭据与 SQLite 锁文件）、有界凭据过滤的 `SyncBundle.raw_sessions`、保留相对子目录结构的原生 JSONL 写回（兼容 Windows 大小写路径改写）与 `materialized-ledger.json` 防回环账本。
  - 在 `loom-bin` 新增 `routes` 守护进程模块（`/api/v1/routes` 含 `GET /api/v1/routes?refresh=true` 按需刷新远端目录，及 `/api/v1/routes/{id}`），与 `/api/v1/peer/{policies,catalog-summary}`、`/api/v1/{policies,catalog/summary}`、`/api/v1/peers/{id}/{policy,catalog-summary}`、`/api/v1/adapters/{discover-apps,preview-scope,schema}`、`/api/v1/workspaces/{id}/{multi-device-context,consolidate}` 及动态 3 档 `syncIntervalSecs`（`PUT /api/v1/settings` 支持 `30` 秒 / `300` 秒 / `0` 仅手动，持久化至 `settings.json` 并经 `sync_cadence_notify` 零重启生效）组成完整控制接口；支持路线驱动自动投递、`new_dir` 目标目录创建与映射注册、同设备跨应用本地执行、`queued_running` 自动重试及未映射远端工作区绑定后即时补写。
  - 落地一等非对称双层 NAT 支持：同步周期及适配器保存/范围/删除时主动推送本地目录摘要（`POST /api/v1/peer/catalog-summary` + `pushed_catalog_digest` / `remote_catalog_cache`，变更触发 `ConfigChanged` WebSocket 广播）、对仅入站节点执行非阻塞后台策略与目录推送（`push_mesh_policies_to_peers` 与 `push_catalog_summary_to_peers`）并支持按需远端目录刷新（`GET /api/v1/routes?refresh=true`）、入站感知的设备添加/发现/诊断（`Inbound Bidirectional Channel`）、扩展常见上级子网探测前缀，以及 Windows NSIS 安装器 CGNAT（`100.64.0.0/10`）防火墙入站规则。
  - 前端将导航「同步内容」重命名为「同步」中心：移除旧版 `DeliveryPolicySection` 与 `PeerPolicyModal`，重构 `SourcesModule` 为单页滚动的 `本机 AI 应用` + `同步流向` 两段式布局（无双子页切换）；升级 `AgentSetupWizard`（扫描命中显示 `已接入` 徽标与零勾选保护）、`SyncRoutesList`（`默认同步` + `配置写入目标` / `新建同步` / `添加去向` 与行内绑定提示）、渐进式 4 重门控 `SyncRouteModal`（库模式仅开关状态、有效目标应用前置门控、纯独立或非 `auto_match` 隐藏缺目录动作、跨应用安全接力 vs 同应用覆盖）与 `ProjectsDisclosureSection`（`本机项目目录`，扁平单行工作区并在无全局资产时隐藏共享技能区）；精简 `DevicesModule`（`[⋯]` 收纳暂停/中转/诊断/移除、`在线 · 入站通道` 提示、`{count} 条同步流向生效中` 与 `管理同步流向` 快捷跳转）及 `TopologyCanvas`（按路线聚合边方向，点击节点/连线跳转按设备筛选「同步」页）；升级 `SessionsModule`（`列表 / 同步动态` 切换、剥离 UUID 前缀的干净标题、默认隐藏非分叉 `main` 分支、`[⋯]` 收纳 MCP 链接复制、`multiDeviceCount > 1` 门控 `多端对齐`、去重摘要与真实 `接力内容预览`、零勾选/受阻路线引导、落盘状态胶囊 + `MaterializeAlignModal`）及 `SettingsModule` 3 档同步频率切换。

## 后续阶段

- **真实 Agent 实战接入（需用户授权目录范围）**：只读 `loom inspect` 探测并配置日常 AI 编程工具（严格排除凭据文件与密钥表），验证跨机实战同步。
- **已完成（Windows 11 官方 NSIS 热升级/热卸载实机验收）**：实机验证官方 `AgentLoom_0.1.0_x64-setup.exe` 在托盘驻留运行态下的热覆盖升级、热卸载清理（3 条防火墙规则与快捷方式归零且保留用户数据）及全新重装全流程通过。
- **移动端真机**：完成 Tauri 2 Android APK / Termux `loom` 实机验证。
- **Linux 桌面实机验证**：完成主流 Linux 发行版原生桌面 GUI 与 `.deb` / `.AppImage` 实机验收。
