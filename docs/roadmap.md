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
- **阶段 3：安全可选写回与多工作区路由**
  - 完成 `loom-core::materialize` 透明 JSONL 写回、跨系统路径改写、写前 `RollbackVault` 快照精准还原、多工作区同步路由、`settings.json` 持久化与真实磁盘占用统计。

## 后续阶段

- **真实 Agent 实战接入（需用户授权目录范围）**：只读 `loom inspect` 探测并配置 Prime Agent / Codex / Qoder / WorkBuddy 等日常工具（严格排除凭据文件与密钥表），验证跨机实战同步。
- **Windows 自动安装器与移动端真机**：打包带局域网 `18790` 防火墙自动放行规则的 Windows `.msi`/NSIS 安装包，并完成 Tauri 2 Android APK / Termux `loom` 实机验证。
- **Linux 桌面实机验证**：完成主流 Linux 发行版原生桌面 GUI 与安装包验收。
