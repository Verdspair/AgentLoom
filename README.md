# AgentLoom

**Local-first synchronization and handoff for multi-agent workflows**

AgentLoom 是一个面向个人家庭局域网与小圈子自用的开源工具，用于在 macOS、Windows、Linux 与 Android 设备间同步 AI Agent 的工作进度与接力摘要。项目遵循**大道至简（零登录、无管理员、无密钥）**、**源码零注释**与**公开仓库零隐私**原则：安装单二进制 `loom` 后无需助记词、口令密库或扫码配对即可直接添加局域网设备并开始同步。

> 当前状态：**已完成 4-Crate 极简无密钥后端与 macOS 本地合成数据验证**（`cargo test --workspace` 共 **83** 项 Rust 单元/集成测试通过，含本地回环双 `loom daemon` 零密钥 HTTP 实时同步与重启持久化测试）。
>
> **诚实测试边界与适用范围：**
> 1. **仅限受信任的个人/家庭私有局域网**：默认监听明文 HTTP（`0.0.0.0:18790`），不提供跨公网加密传输、防局域网窃听或多用户 RBAC 权限隔离；严禁将端口直接暴露至公网。
> 2. **跨机与跨端尚未完成真机验收**：Windows、Linux、Android（APK / Termux）及跨主路由/子路由真实多机局域网联调尚未完成；`--enable-mdns` 仅完成编译与接口接线，尚未在真实多机网络下验证。
> 3. **前端与桌面壳实机联调待完成**：`apps/web-console` 的现有 Vitest 单测基于本地演示引擎与 mocked `fetch`，且 `apps/desktop-mobile` Tauri 2 外壳尚未完成与无密钥 `loom daemon` 的真机端到端验收。
> 4. **第三方 Agent 兼容性**：内核零厂商硬编码预设，不同 Agent 的日志读取与原生续聊能力仍须按产品和版本逐项实测。

## 核心架构与模块

- **单多模式核心二进制 `loom`（4 个高内聚 Rust Crate）**
  - `crates/loom-adapter`：零预设声明式 Adapter YAML v1（离线 Draft 2020-12 Schema）、四级配置继承与溯源、`PathRef` 跨 OS 安全解析、有界只读目录嗅探、`dry-run` 计划器，以及 `TextLogBlock` / `SqliteSliceBlock` / `WorkspaceAssetBlock` / `AgentGraphBlock`。
  - `crates/loom-core`：`LoomEngine`、`AuthorityStore`（内容寻址不可变对象、`outbox`/`inbox` `.loom.json` 同步包）、`SyncPipeline`（增量游标采集与 SHA-256 幂等入库）、UHL v1.0 确定性提取与 RFC 8785 JCS ID、`catalog.sqlite`（FTS5 搜索 / 日报 / 清理预览 / 可重建）、统一 `EventBus`、无感写前 `RollbackVault` 快照（默认保留最近 10 份）、`ApplyCoordinator`（运行中排队防损坏与离线并发双分叉保护）及 `EnvCoordinator`。
  - `crates/loom-net`：无密钥局域网直接 HTTP/JSON 对等客户端 `PeerClient`（显式禁用代理，天然支持主路由/子路由等跨子网直连）、可选 mDNS 广播与发现（`mdns-sd` 0.13，`LanAdvertiser` / `discover_lan_peers`），以及 `diagnose_peer`（`198.18.0.0/16` FakeIP 识别与 TCP 连通性/RTT 检测）。
  - `crates/loom-bin`：装配单二进制 `loom`，提供 6 个模式：`daemon`、`inspect`、`adapter`、`mcp`、`sync`、`env`。
- **默认同步范围与可选环境差异**
  - **默认仅同步历史会话进度（`history_only`）**：仅同步提取后的会话摘要、UHL 接力记录与检查点清单，默认不同步工作区代码资产或运行环境。
  - **可选工作区与异构环境适配（默认关闭）**：按工作区切换至 `diff_aware` 或 `local_prepare` 后，可通过 `loom env diff <dir> --json` 检查 `mise.toml`、`uv.lock`、`pnpm-lock.yaml`、`package-lock.json`、`Cargo.lock`、`go.sum`、`devcontainer.json` 的锁文件指纹与 `os/arch` 漂移并预览本机重建命令，不跨端搬运二进制或虚拟环境。
- **前端与桌面外壳**
  - `apps/web-console`：React + TypeScript + Vite + Tailwind + `@xyflow/react` + CodeMirror 6 + ECharts，可通过 `loom daemon --enable-webui` 直接托管静态构建产物。
  - `apps/desktop-mobile`：Tauri 2 桌面托盘与移动端薄壳工程。
- **质量与隐私守门 `scripts/repo_check.py`**
  - 词法级源码零注释检查（`crates/`、`apps/`、`scripts/`）、隐私关键词/路径/IP 扫描与 `docs/research/` 排除校验。

## 本地开发与验证命令

```bash
# 运行全部 4 个 Rust Crate 单元与集成测试（83 项，含双节点零密钥 HTTP 实时同步）
cargo test --workspace

# 启动本机 loom daemon 并托管内嵌 WebUI（默认监听 0.0.0.0:18790，每 5 秒同步一次）
cargo run -p loom-bin -- daemon --enable-webui

# 按需覆盖监听地址、设备名或开启可选 mDNS 发现
cargo run -p loom-bin -- daemon --bind 127.0.0.1:18790 --device-name demo-mac --enable-webui --enable-mdns

# 检测指定工作区的锁文件环境指纹与本机重建计划预览（JSON 输出）
cargo run -p loom-bin -- env diff /Users/alice/projects/demo-app --json

# 查看本机同步状态或诊断对端连通性（FakeIP 与 TCP 探测）
cargo run -p loom-bin -- sync status --json
cargo run -p loom-bin -- sync diagnose --peer 192.0.2.10:18790 --json

# 前端依赖安装、类型检查、单测与静态产物构建
pnpm --dir apps/web-console install
pnpm --dir apps/web-console exec tsc --noEmit
pnpm --dir apps/web-console test
pnpm --dir apps/web-console build

# 运行零注释与公开仓库隐私门禁自检（若工作区存在尚未暂存的删除文件，需先 git add 暂存后再运行）
python3 scripts/repo_check.py
```

## 文档

- **核心决策（现行基准）：** [ADR-0003 · 大道至简：无密钥、无管理员的个人局域网架构](docs/adr/0003-radical-simplicity-no-keys-no-admin.md)
- [设计边界与验证状态](docs/architecture/00-boundaries.md) · [总体架构](docs/architecture/01-system-overview.md)
- [同步与适配](docs/architecture/02-sync-and-adapters.md) · [设备互联和 Android](docs/architecture/04-networking-and-devices.md)
- [图形管理台](docs/architecture/05-gui-console-spec.md) · [Adapter 规范](docs/specs/adapter-schema.md) · [UHL 接力规范](docs/specs/uhl-handoff-schema.md)
- [历史架构决策 ADR-001](docs/adr/0001-key-decisions.md) · [路线图](docs/roadmap.md) · [协作规则](AGENTS.md)
- 已由 ADR-0003 取代的历史安全/加密控制面文档：[管理员和安全（已取代）](docs/architecture/03-security-and-admin-key.md) · [ADR-002 CBOR/mTLS 控制面（已取代）](docs/adr/0002-control-plane-cbor-over-mtls.md)

本机调研原稿位于 `docs/research/`，已在 `.gitignore` 中默认排除，不纳入公开版本控制。
