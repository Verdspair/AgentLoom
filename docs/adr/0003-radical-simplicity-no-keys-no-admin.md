# 架构决策 0003 · 大道至简：无密钥、无管理员的个人局域网架构

**状态：已接受**  
**取代范围：** 取代 [`03-security-and-admin-key.md`](../architecture/03-security-and-admin-key.md)、[ADR-005（管理员主密钥、系统钥匙串和工作区 RBAC）](0001-key-decisions.md#adr-005--管理员主密钥系统钥匙串和工作区-rbac)、[控制面演进文件 0002（确定性 CBOR over mTLS 1.3 与 SPAKE2 配对）](0002-control-plane-cbor-over-mtls.md)，以及 [ADR-001](0001-key-decisions.md#adr-001--托管-syncthing只复制密文不可变对象) 与 [ADR-002](0001-key-decisions.md#adr-002--单多模式-rust-二进制与五-crate) 中引入的密文封包、密钥派生、管理员防御层、五 Crate 中的 `loom-crypto` 及 Syncthing Sidecar。  
**相关文档：** [`README.md`](../../README.md) · [`0001-key-decisions.md`](0001-key-decisions.md) · [`0002-control-plane-cbor-over-mtls.md`](0002-control-plane-cbor-over-mtls.md) · [`01-system-overview.md`](../architecture/01-system-overview.md) · [`04-networking-and-devices.md`](../architecture/04-networking-and-devices.md)

> 说明：本决策沿用并保留了 `ADR-003`（零绑定预设内核与声明式积木）、`ADR-004`（写前静默快照、运行中排队与离线双分叉）、`ADR-006`（Tauri 2 按需薄壳）、`ADR-007`（CodeMirror 6、单一可重建 `catalog.sqlite` 与 `EventBus`）、`ADR-008`（默认零 LLM 与可选 OpenAI-Compatible 摘要）及 `ADR-010`（自有源码零注释与公开仓库零隐私门禁）的核心工程设计，仅彻底剥离其中的管理员、密钥、RBAC 与密文防御层。既有架构设计稿与前端界面中残留的早期安全模型表述，后续以本决策及当前代码实现为准。

## 背景

AgentLoom 的核心目标场景是**个人家庭局域网及小圈子自用**：在用户本人掌握的 macOS、Windows、Linux 与移动端设备之间，同步与接力不同 AI Agent 的会话工作进度。

前期架构参考多租户零信任对抗模型，引入了 `crates/loom-crypto` 及一套复杂的多层防御与传输基础设施：

- **重型密钥与管理员体系**：24 词 BIP-39 助记词派生根密钥、Argon2id + XChaCha20-Poly1305 加密 `admin-vault.enc`、四端 OS 钥匙串持久化、Ed25519 单调 `AdminPolicy` 策略链、防回滚高水位、策略分叉冻结与恢复门限；
- **复杂握手与配对流程**：长度前缀确定性 CBOR over 双向 SPKI 公钥钉扎 TLS 1.3 控制面、ALPN 协议隔离、`OperationJournal` 幂等账本、QR + SPAKE2 短码配对、TOFU 人工指纹比对以及基于 `approval_token` 的管理员审批票据；
- **密文数据面与双进程运维**：工作区 `epoch` 密钥封装、`age` / `SOPS` 独立秘密通道以及隔离托管的 Syncthing Sidecar 进程。

在个人与家庭实际使用中，上述设计带来了显著失衡的工程与操作代价：

1. **依赖树与跨平台维护沉重**：大量密码学、密钥存储、mTLS 握手与 Sidecar 进程管理代码放大了依赖审计面和跨平台构建/排障复杂度；
2. **日常使用摩擦极高**：用户仅想在客厅桌面机和书房笔记本之间同步一条会话进度，却被迫经历建域、抄写 24 词助记词、解锁密库、扫码对指纹和审批授权等重型仪式；
3. **家庭跨子网拓扑受阻**：家庭网络常存在主路由/子路由 NAT、Mesh 节点或有线/无线不同网段，过度依赖局域网多播发现与双进程 Sidecar 反而增加了连接失败面。

## 决策

围绕「大道至简、零登录即可使用、默认只同步最关键的历史进度」原则，确立以下四项核心架构演进决策：

### 1. 彻底移除 `crates/loom-crypto` 及全部密钥/管理员/配对/RBAC 防御层

- 永久移除 `crates/loom-crypto`，并清理 `crates/loom-net` 中原有的 `control`、`enrollment`、`journal`、`pairing`、`provider`、`syncthing`、`tls` 模块；
- 移除管理员主密钥、助记词、口令密库、OS 钥匙串集成、`AdminPolicy` 链、工作区 `Owner / Member / Viewer / BlindVault` RBAC、`age/SOPS` 项目秘密通道与 `approval_token` 审批流；
- **零登录开箱即用**：安装并启动 `loom` 后无需任何注册、登录、解锁或扫码配对；节点首次启动自动生成并持久化本机设备档案（`device.json`），可直接添加局域网设备（`POST /api/v1/peers`）、保存/启用 Adapter、绑定工作区与调整运行配置。

### 2. 后端收敛为 4 个极简高内聚 Crate 与 6 模式单二进制 `loom`

后端 Workspace 收敛为 4 个职责单一、无重型密码学和 Sidecar 依赖的 Rust Crate：

| Crate | 核心职责 |
| --- | --- |
| `loom-adapter` | 零预设声明式 Adapter YAML v1（离线 Draft 2020-12 JSON Schema）、四级配置继承与溯源、`PathRef` 跨 OS 安全解析、有界只读扫描、`dry-run` 计划器及通用积木（`TextLogBlock` / `SqliteSliceBlock` / `WorkspaceAssetBlock` / `AgentGraphBlock`）。 |
| `loom-core` | `LoomEngine`、`AuthorityStore`（内容寻址不可变对象、清单及 `outbox`/`inbox` `.loom.json` 同步包）、`SyncPipeline`（增量游标采集与幂等收发）、UHL v1.0 确定性提取与 RFC 8785 JCS ID、`catalog.sqlite`（FTS5 全文检索、日报与可重建投影）、统一 `EventBus`、`RollbackVault`、`ApplyCoordinator` 与 `EnvCoordinator`。 |
| `loom-net` | 极简无密钥 HTTP/JSON 对等客户端 `PeerClient`、可选 mDNS 局域网广播与发现（`mdns-sd` 0.13，`LanAdvertiser` / `discover_lan_peers`），以及轻量网络诊断 `diagnose_peer`（`198.18.0.0/16` FakeIP 识别与 TCP 连通性/RTT 检测）。 |
| `loom-bin` | 装配单多模式可执行文件 `loom`，统一提供 `daemon`、`inspect`、`adapter`、`mcp`、`sync`、`env` 六个模式。 |

### 3. 设备互联采用无密钥局域网直接 HTTP/JSON 同步（兼容可选 mDNS 发现）

- `loom daemon` 默认监听 `0.0.0.0:18790`（支持 `--bind` 自定义监听地址），向同局域网对等节点直接暴露 `/api/v1/peer/info`、`/api/v1/peer/bundles` 与 `/api/v1/peer/bundles/{bundle_id}`；
- `PeerClient` 基于 `reqwest` 直接通过 HTTP/JSON 双向拉取与推送 `.loom.json` 同步包（默认每 `sync_interval_secs = 5` 秒轮询一次，也可通过 `POST /api/v1/sync/now` 立即触发），并显式设置 `.no_proxy()` 与禁止重定向，防止本机系统代理截断局域网内网直连；
- **天然适配家庭跨子网直连**：用户只需在任意一端填写对端可达的 `http://<peer-ip>:18790` 即可互联，即使设备分处家庭主路由与子路由的不同网段，只要三层路由可达即可直接同步，无需组播穿透；
- **兼容可选 mDNS 发现**：同二层网段下可通过 `loom daemon --enable-mdns` 广播 `_agentloom._tcp.local.` 服务，并通过 `POST /api/v1/peers/discover` 自动发现同网段节点。

### 4. 默认同步范围确立为「仅同步历史会话进度（`history_only`）」

- 工作区同步模式 `WorkspaceSyncMode` 默认值为 `history_only`：每次同步仅采集会话文本日志与安全数据库切片，物化为 UHL `SessionDigest` 与不可变清单并封装为 `.loom.json` 同步包跨端交换，**默认不同步工作区代码文件或运行环境**；
- 工作区资产与异构运行环境（macOS / Windows / Linux）作为**默认关闭的可选附加项**，按工作区显式切换：
  - `diff_aware`：除会话进度外，额外采集 `WorkspaceAssets` 与当前工作区锁文件环境指纹（扫描 `mise.toml`、`uv.lock`、`pnpm-lock.yaml`、`package-lock.json`、`Cargo.lock`、`go.sum`、`.devcontainer/devcontainer.json`、`devcontainer.json` 的 SHA-256 摘要及本机 `os/arch`）；
  - `local_prepare`：在差异比对基础上生成本机环境重建命令预览与准备计划（`EnvPlan`），由用户在本机按需执行，不跨设备复制二进制、虚拟环境或运行中进程；
- 提供独立命令 `loom env diff <dir> [--workspace <id>] [--source-fp <file>] --json` 及接口 `GET /api/v1/workspaces/{id}/env-diff`，用于快速核对源端与本机的锁文件漂移和平台变化。

## 权衡与后果

### 显式安全边界与不适用场景

本架构明确牺牲多方零信任隔离以换取个人自用的极简体验，**仅适用于用户自主信任的个人/家庭私有局域网**：

1. **不提供跨公网加密传输**：`loom daemon` 默认监听明文 HTTP 端口（`0.0.0.0:18790`），**严禁直接将端口暴露到公网**。如用户需要跨广域网或出差远程同步，必须自行在传输层之外使用 Tailscale、WireGuard 或 SSH 端口转发等私有加密网络承载，而非依赖 AgentLoom 内置加密；
2. **不提供防局域网窃听或主动篡改能力**：同一局域网内能够访问该 HTTP 端口的主机均可查询状态、拉取或推送同步包并调用配置接口；如处在不完全可信的公共 Wi-Fi 或多人共享局域网中，应关闭 `loom daemon` 或将 `--bind` 限制为 `127.0.0.1:18790`；
3. **不提供多用户权限隔离或秘密托管**：不再区分工作区 Owner / Member / Viewer / BlindVault 角色，也不再提供设备永久吊销或 `age/SOPS` 项目秘密通道；同一网络中的设备默认属于同一位受信任个人用户的个人节点。

### 保留的数据安全与工程保障

移除加密与管理员防御层并不意味着放任本地数据损坏；以下数据完整性与工程保护机制继续在核心层生效：

1. **无感写前 Rollback 快照（`RollbackVault`）**：任何经由 `ApplyCoordinator` 执行的目标写入前，先对受影响文件捕获 preimage 并校验 SHA-256 摘要，同步写入提交日志（`CommitJournalEntry`）；默认保留最近 **10 份** 快照（`DEFAULT_RETAIN_SNAPSHOTS = 10`），支持固定保护与可撤销恢复（恢复自身也会先生成 undo 快照）；
2. **运行中排队防损坏**：`ApplyCoordinator` 在检测到目标 Agent 进程处于运行状态（`TargetRunning`）时自动将写入放入 `QueuedWaitingExit` 队列，无法验证写屏障时保持 `Held`，仅在确认已停止（`VerifiedStopped`）后才落盘，避免写坏正在运行中的会话日志或数据库；
3. **离线并发双分叉保护**：检测到共同祖先之后两侧发生并发修改时，返回 `ApplyOutcome::Forked` 并保留双分叉记录，拒绝以时间戳后覆盖前的方式静默丢弃进度；
4. **内容寻址校验与零注释/零隐私门禁**：`AuthorityStore` 对对象执行 `sha256` 完整性校验并对已入库 `.loom.json` 同步包执行幂等去重；源码零注释与公开仓库零隐私检查（`scripts/repo_check.py` 与 `AGENTS.md`）继续作为强制仓库门禁保留。


## 去中心化对等原则

- **无中心服务器、无主从权威**：每台安装 AgentLoom 的设备运行完全平等的 `loom` 实例，各自保存本地不可变同步包与可重建 `catalog.sqlite`。
- **多跳去中心化扩散（Gossip）**：任意节点通过 `/api/v1/peer/bundles` 同时共享本地生成的 `outbox/` 与已校验入库的 `inbox/` 不可变同步包；当形成 `A ↔ B ↔ C` 链式或离线错峰拓扑时，中间节点 `B` 自动将 `A` 的历史进度幂等扩散给 `C`，且按 `bundleId` 去重不产生循环推送。
- **可选常开节点仅为普通对等体**：若用户使用闲置电脑或 NAS 常开运行 `loom daemon` 辅助错峰接力，该节点不享有任何特殊管理权，随时可撤除而不影响其他节点自治。
