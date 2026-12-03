# AgentLoom

**Decentralized, local-first synchronization and handoff for multi-agent workflows**

AgentLoom 是一个面向个人与小圈子自用的开源工具，用于在 macOS、Windows、Linux 与移动设备间同步 AI Agent 的工作进度与接力摘要。项目遵循**去中心化（零云服、无中心权威、平等对等与多跳 Gossip 扩散）**、**大道至简（零登录、无管理员、无密钥）**、**零绑定厂商预设**、**源码零注释**与**公开仓库零隐私**原则：每台设备都是独立完整的对等节点，装上客户端后无需云账号、SSH、助记词、口令密库或扫码配对即可直接发现/连接局域网设备并开始同步。

> 当前验证状态：
> - **已真机 / CI 验证通过**：
>   - **macOS (arm64)**：全工作区 Rust 测试 + 前端 12 项单测 + `pnpm check`（0 注释 / 0 隐私泄露）+ 官方 Tauri 2 一体化启动器（`AgentLoom.app` / `.dmg`，内置 `embed-webui` Sidecar，空载 ~13.5 MiB RSS）+ 真实局域网 IP 识别 + 手机视口浏览器直访内嵌 WebUI。
>   - **Windows 11 (x64)**：全工作区 88+ 原生 Rust 测试 0 警告通过 + Release 内嵌 WebUI `loom.exe` 与 `AgentLoom.exe` 启动器（实测交互桌面自动静默拉起 `loom.exe`，无黑窗）+ 与 macOS 跨家庭子网（`10 ms`）真实双向 HTTP 同步、版本协商与安全写回/快照回滚验收。
>   - **Linux (`ubuntu-latest` GitHub Actions CI)**：`repo_check` + `rustfmt` + `clippy` + 全工作区单测 + 前端 `typecheck/test/build` + `loom-bin --features embed-webui` 绿灯通过。
> - **尚未真机实测**：Linux 桌面 GUI 实机、Android APK 与 Termux 实机、Windows `.msi`/NSIS 自动安装器，以及真实生产第三方 Agent（如 Prime Agent / Codex / Qoder / WorkBuddy）目录的跨机配置与续聊验收。

## 设备互联方式与权限说明（零 SSH）

AgentLoom 设备间互联**完全不依赖 SSH、VPN 或公网中转**，全部由内置 `loom` 使用两层标准局域网协议完成：

1. **自动发现（同 Wi-Fi / 同子网）**：内置 mDNS / Bonjour（UDP `5353`，`_agentloom._tcp.local.`）；新设备首页空状态自动静默发现附近设备并提供「一键连接」。
2. **数据同步与规则复用**：局域网直连 HTTP/JSON（TCP `18790`，显式 `.no_proxy()` 绕过本地代理）；支持单向建连双向同步、跨版本协议协商、3 节点以上去中心化多跳 Gossip 扩散（`outbox` + `inbox` 幂等去重），以及对等设备间脱敏 Adapter YAML 模板一键复用。
3. **手机/平板零安装直连**：「设备 → 手机接入」页内置本地离线 SVG 二维码，手机连同一 Wi-Fi 扫码即在浏览器打开完整 4 页界面。

### 各平台首次授权边界

| 平台 | 应用自身认证 | 操作系统级首次授权 |
|---|---|---|
| **macOS** | 无（0 密码/0 密钥） | 首次系统弹窗「允许查找并连接本地网络上的设备」点允许；接入受保护目录时确认一次目录访问 |
| **Windows** | 无（0 密码/0 密钥） | 放行一次局域网私有网段入站 TCP `18790`（便携版点一次防火墙弹窗；未来安装器可自动写入规则） |
| **Linux** | 无（0 密码/0 密钥） | 无防火墙发行版 0 操作；开启 `ufw`/`firewalld` 时放行局域网 TCP `18790` |
| **手机/平板浏览器** | 无（0 密码/0 密钥） | **0 项系统授权**，同 Wi-Fi 扫码或打开电脑本机地址即用 |

## 核心架构与目录结构

项目采用标准的 **Rust Cargo Workspace + 根目录 pnpm Monorepo + Tauri 2 官方 Sidecar** 结构：

- **单多模式核心二进制 `loom`（4 个高内聚 Rust Crate）**
  - `crates/loom-adapter`：零预设声明式 Adapter YAML v1（离线 Draft 2020-12 Schema）、四级配置继承与溯源、`PathRef` 跨 OS 安全解析、有界只读目录嗅探、`dry-run` 计划器，以及 `TextLogBlock` / `SqliteSliceBlock` / `WorkspaceAssetBlock` / `AgentGraphBlock`。
  - `crates/loom-core`：`LoomEngine`、`AuthorityStore`（不可变对象与 `outbox`/`inbox` 多跳分发）、`SyncPipeline`（增量游标采集与跨版本宽容入库）、UHL v1.0 确定性提取与受控模型提炼、`catalog.sqlite`（FTS5 搜索 / 日报 / 可重建）、统一 `EventBus`、无感写前 `RollbackVault` 快照（默认留最近 10 份）、`ApplyCoordinator`、`materialize`（可选安全 JSONL 写回 + 跨系统路径改写）与 `EnvCoordinator`。
  - `crates/loom-net`：无密钥局域网直连 HTTP/JSON 对等客户端 `PeerClient`（含对等规则模板拉取与跨版本协议协商）、真实局域网 IPv4 自动识别 `lan_ip`（过滤回环与 FakeIP）、mDNS 广播与发现及连通性诊断 `diagnose_peer`。
  - `crates/loom-bin`：装配单二进制 `loom`（可选 `embed-webui` 内嵌前端），提供 6 个模式：`daemon`（模块化 `daemon/{mod,peers,sessions,adapters,workspaces,settings}.rs`）、`inspect`、`adapter`、`mcp`、`sync`（含 `status` / `diagnose` / `materialize`）、`env`。
- **图形客户端与启动器**
  - `apps/web-console`：React 19 + TypeScript + Vite 6 + Tailwind v4 + CodeMirror 6 + `@xyflow/react` + ECharts + 离线 `qrcode` SVG，极简 4 页界面（`会话` / `设备` / `接入` / `设置`）与 M1「双丝入梭」品牌图标，桌面端支持系统原生文件夹选择器。
  - `apps/desktop-mobile`：Tauri 2 官方 Sidecar 一体化外壳（`tauri-plugin-shell` + `tauri-plugin-dialog` 仅限桌面目标，Android/iOS 依赖干净隔离；启动自动拉起内置 `loom` Sidecar 并开启 `--enable-webui --enable-mdns`，关窗留托盘，退出自动回收）。
- **质量与打包脚本**
  - `scripts/repo_check.py`：词法级源码零注释检查、隐私路径/IP/Token 扫描、`docs/research/` 与 Tauri `gen/` 追踪拦截。
  - `scripts/stage_sidecar.py`：跨平台编译 `loom --features embed-webui` 并按 Tauri 官方 `externalBin` 规范就位。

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

- **现行核心决策：** [ADR-0003 · 大道至简与去中心化：无密钥、无管理员的个人局域网架构](docs/adr/0003-radical-simplicity-no-keys-no-admin.md)
- [设计边界与验证状态](docs/architecture/00-boundaries.md) · [总体架构](docs/architecture/01-system-overview.md)
- [同步与适配](docs/architecture/02-sync-and-adapters.md) · [设备互联、去中心化多跳与跨版本兼容](docs/architecture/04-networking-and-devices.md)
- [图形管理台](docs/architecture/05-gui-console-spec.md) · [Adapter 规范](docs/specs/adapter-schema.md) · [UHL 接力与写回规范](docs/specs/uhl-handoff-schema.md)
- [路线图](docs/roadmap.md) · [协作规则](AGENTS.md)
- 历史归档（已由 ADR-0003 取代）：[历史 ADR-001](docs/adr/0001-key-decisions.md) · [ADR-002 CBOR/mTLS](docs/adr/0002-control-plane-cbor-over-mtls.md) · [历史管理员与安全模型](docs/architecture/03-security-and-admin-key.md)

本机调研原稿位于 `docs/research/`，已在 `.gitignore` 中默认排除，不纳入公开版本控制。
