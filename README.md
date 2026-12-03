# AgentLoom

**Local-first synchronization and handoff for multi-agent workflows**

AgentLoom 是一个面向个人家庭局域网与小圈子自用的开源工具，用于在 macOS、Windows、Linux 与 Android 设备间同步 AI Agent 的工作进度与接力摘要。项目遵循**去中心化（零云服、无中心权威、平等对等与多跳 Gossip 扩散）**、**大道至简（零登录、无管理员、无密钥）**、**零绑定厂商预设**、**源码零注释**与**公开仓库零隐私**原则：每台设备都是独立完整的对等节点，装上客户端后无需云账号、助记词、口令密库或扫码配对即可直接发现/连接局域网设备并开始同步。

> 当前验证状态：
> - **已真机实测通过**：
>   - **macOS (arm64)**：全工作区 Rust 测试 + 前端 12 项单测 + `pnpm check`（0 注释 / 0 隐私泄露）+ 官方 Tauri 2 一体化启动器（`AgentLoom.app` 34.1 MiB / `.dmg` 12.1 MiB，双击自动拉起内嵌 WebUI 的 `loom` Sidecar，空载 ~13.5 MiB RSS）+ 真实局域网 IP 识别 + 局域网浏览器直访内嵌 WebUI。
>   - **Windows 11 (x64)**：全工作区 87+ 原生 Rust 测试 + Release 内嵌 WebUI `loom.exe`（空载 ~16.2 MiB RSS）与 `AgentLoom.exe` 启动器 + 与 macOS 跨家庭子网（`10 ms`）真实双向 HTTP 同步、版本协商与安全写回/快照回滚验收。
> - **尚未真机实测**：Linux 无头/桌面端、Android APK 与 Termux 实机、以及真实生产第三方 Agent（如 Prime Agent / Codex / Qoder / WorkBuddy）数据的跨机配置与续聊验收。

## 核心架构与目录结构

项目采用标准的 **Rust Cargo Workspace + 根目录 pnpm Monorepo + Tauri 2 官方 Sidecar** 结构：

- **单多模式核心二进制 `loom`（4 个高内聚 Rust Crate）**
  - `crates/loom-adapter`：零预设声明式 Adapter YAML v1（离线 Draft 2020-12 Schema）、四级配置继承与溯源、`PathRef` 跨 OS 安全解析、有界只读目录嗅探、`dry-run` 计划器，以及 `TextLogBlock` / `SqliteSliceBlock` / `WorkspaceAssetBlock` / `AgentGraphBlock`。
  - `crates/loom-core`：`LoomEngine`、`AuthorityStore`（内容寻址不可变对象、`outbox`/`inbox` `.loom.json` 同步包）、`SyncPipeline`（增量游标采集与跨版本宽容入库）、UHL v1.0 确定性提取与可选摘要提炼、`catalog.sqlite`（FTS5 搜索 / 日报 / 可重建）、统一 `EventBus`、无感写前 `RollbackVault` 快照（默认保留最近 10 份）、`ApplyCoordinator`、`materialize`（可选安全 JSONL 写回 + 跨系统路径改写）与 `EnvCoordinator`。
  - `crates/loom-net`：无密钥局域网直连 HTTP/JSON 对等客户端 `PeerClient`（显式 `.no_proxy()` 绕过本地代理，支持单向建连双向同步与跨版本协议协商）、真实局域网 IPv4 自动识别 `lan_ip`（过滤回环与 `198.18.0.0/15` FakeIP）、mDNS 广播与发现（`mdns-sd` 0.13）及连通性诊断 `diagnose_peer`。
  - `crates/loom-bin`：装配单二进制 `loom`（支持可选 `embed-webui` 特性将前端静态产物内嵌进二进制），提供 6 个模式：`daemon`、`inspect`、`adapter`、`mcp`、`sync`（含 `status` / `diagnose` / `materialize`）、`env`。
- **图形客户端与启动器**
  - `apps/web-console`：React 19 + TypeScript + Vite 6 + Tailwind v4 + CodeMirror 6 + `@xyflow/react` + ECharts，极简 4 页界面（`会话` / `设备` / `接入` / `设置`），可由 `loom daemon --enable-webui` 内嵌直出供手机/平板/局域网浏览器零安装访问。
  - `apps/desktop-mobile`：Tauri 2 官方 Sidecar 一体化桌面与移动端外壳（启动时自动拉起内置 `loom` Sidecar 并开启 `--enable-webui --enable-mdns`，关窗留托盘，退出自动回收）。
- **质量与隐私守门**
  - `scripts/repo_check.py`：词法级源码零注释检查、隐私路径/IP/Token 扫描、`docs/research/` 与 Tauri `gen/` 追踪拦截。
  - `scripts/stage_sidecar.py`：跨平台编译 `loom`（`--features embed-webui`）并按 Tauri 官方 `externalBin` 规范就位。

## 常用开发与打包命令

```bash
# 运行全仓质量门禁（零注释 + 零隐私 + rustfmt + clippy + cargo test + tsc + vitest + vite build）
pnpm check

# 启动本机 loom daemon（自动识别真实局域网 IP，开启 mDNS 发现并托管内嵌 WebUI）
cargo run -p loom-bin --features embed-webui -- daemon --enable-webui --enable-mdns

# 一键打包当前平台的官方 Tauri 2 一体化启动器（内置 embed-webui loom Sidecar）
pnpm tauri:build

# 检测工作区锁文件环境指纹与本机重建命令预览（JSON）
cargo run -p loom-bin -- env diff /Users/alice/projects/demo-app --json

# 查看同步状态、诊断对端连通性，或安全写回单条会话 JSONL（自动写前快照与路径改写）
cargo run -p loom-bin -- sync status --json
cargo run -p loom-bin -- sync diagnose --peer 192.0.2.10:18790 --json
cargo run -p loom-bin -- sync materialize --session <id> --target-dir /tmp/handoff --json
```

## 文档

- **现行核心决策：** [ADR-0003 · 大道至简：无密钥、无管理员的个人局域网架构](docs/adr/0003-radical-simplicity-no-keys-no-admin.md)
- [设计边界与验证状态](docs/architecture/00-boundaries.md) · [总体架构](docs/architecture/01-system-overview.md)
- [同步与适配](docs/architecture/02-sync-and-adapters.md) · [设备互联与跨版本兼容](docs/architecture/04-networking-and-devices.md)
- [图形管理台](docs/architecture/05-gui-console-spec.md) · [Adapter 规范](docs/specs/adapter-schema.md) · [UHL 接力与写回规范](docs/specs/uhl-handoff-schema.md)
- [路线图](docs/roadmap.md) · [协作规则](AGENTS.md)
- 历史归档（已由 ADR-0003 取代）：[历史 ADR-001](docs/adr/0001-key-decisions.md) · [ADR-002 CBOR/mTLS](docs/adr/0002-control-plane-cbor-over-mtls.md) · [历史管理员与安全模型](docs/architecture/03-security-and-admin-key.md)

本机调研原稿位于 `docs/research/`，已在 `.gitignore` 中默认排除，不纳入公开版本控制。
