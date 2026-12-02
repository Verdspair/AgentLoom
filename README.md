# AgentLoom

**Local-first synchronization and handoff for multi-agent workflows**

AgentLoom 是一个面向个人与小圈子的开源工具，用于在 macOS、Windows、Linux 与 Android 设备间局域网同步经授权的 Agent 会话、项目资产、工作进度与可选环境声明。默认局域网优先、支持带出门离线工作与回网后自动补齐，内核零厂商硬编码预设。

> 当前状态：**MVP 核心代码、统一图形管理台与 Tauri 2 外壳已完成并在 macOS 合成数据下通过单元/集成/冒烟验证**（含真实双节点 `syncthing v2.1.7` 托管密文对象复制与 `loom daemon` 实时 WebUI 联调）；Windows、Linux、Android 真机端到端验收尚未完成，不同第三方 Agent 的读取与原生续聊能力仍须按产品与版本逐项实测。

## 核心架构与模块

- **单多模式核心二进制 `loom`（5 个高内聚 Rust Crate）**
  - `crates/loom-crypto`：24 词 BIP-39 管理员主密钥、Argon2id + XChaCha20-Poly1305 `admin-vault.enc`、原生非漫游钥匙串缓存、`AdminPolicy` 单调链与分叉冻结、工作区 epoch 密文封包、独立 `age` 项目秘密通道与凭据硬拒绝防火墙。
  - `crates/loom-adapter`：零预设声明式 Adapter YAML v1（离线 Draft 2020-12 Schema）、四级配置继承与溯源、`PathRef` 跨 OS 安全解析、有界只读 `AutoInspector`、`TextLogBlock` / `SqliteSliceBlock` / `WorkspaceAssetBlock` / `AgentGraphBlock` 与 `dry-run` 计划器。
  - `crates/loom-core`：UHL v1.0 确定性提取与 RFC 8785 JCS ID、`TaskGraph` 冲突/环检测、`.agent-sync/HANDOFF.md` 渲染、可选 OpenAI-Compatible 润色、`catalog.sqlite`（FTS5 搜索 / 日报 / 磁盘清理预览 / 可重建）、统一 `EventBus`、写前静默 `RollbackVault`（默认保留最近 10 份）、`ApplyCoordinator` 与声明式 `EnvCoordinator`。
  - `crates/loom-net`：长度前缀确定性 CBOR over 双向 SPKI 钉扎 TLS 1.3 控制面、QR + SPAKE2 配对、隔离托管 Syncthing Sidecar、`TransportProvider` 多路径滞回择优与 7 层网络/FakeIP 自检。
  - `crates/loom-bin`：装配单二进制 `loom`（`daemon` / `inspect` / `adapter` / `mcp` / `sync` 五模式）。
- **统一跨平台前端 `apps/web-console`**：React + TypeScript + Vite + Tailwind + `@xyflow/react` + CodeMirror 6 + ECharts，涵盖 6 大核心模块、6 项拓展与双模 `LoomTransport`（Tauri IPC / Loopback HTTP+WS / 离线预览模式）。
- **轻量化外壳 `apps/desktop-mobile`**：Tauri 2 桌面托盘（关窗销毁 WebView）+ Android 移动端壳。
- **质量与隐私守门 `scripts/repo_check.py`**：词法级源码零注释检查、隐私关键词/路径扫描与 `docs/research/` 排除校验。

## 本地开发与验证命令

```bash
# 运行全部 5 个 Rust Crate 单元与集成测试
cargo test --workspace

# 运行真实双节点 Syncthing v2.1.7 托管密文复制集成测试（需本机已安装 syncthing v2.1.7）
AGENTLOOM_TEST_SYNCTHING=$(which syncthing) cargo test -p loom-net -- --ignored

# 前端类型检查、单测与生产构建
pnpm --dir apps/web-console install
pnpm --dir apps/web-console exec tsc --noEmit
pnpm --dir apps/web-console test
pnpm --dir apps/web-console build

# 启动本机 Loopback Daemon 与内嵌 WebUI（仅监听 127.0.0.1）
cargo run -p loom-bin -- daemon --enable-webui --http-port 18790

# 运行零注释与公开仓库隐私门禁自检
python3 scripts/repo_check.py
```

## 文档

- [设计边界与验证状态](docs/architecture/00-boundaries.md) · [总体架构](docs/architecture/01-system-overview.md)
- [同步与适配](docs/architecture/02-sync-and-adapters.md)
- [管理员和安全](docs/architecture/03-security-and-admin-key.md)
- [设备互联和 Android](docs/architecture/04-networking-and-devices.md)
- [图形管理台](docs/architecture/05-gui-console-spec.md)
- [Adapter 规范](docs/specs/adapter-schema.md) · [UHL 接力规范](docs/specs/uhl-handoff-schema.md)
- [架构决策 ADR-001](docs/adr/0001-key-decisions.md) · [ADR-002 控制面演进](docs/adr/0002-control-plane-cbor-over-mtls.md)
- [路线图](docs/roadmap.md) · [协作规则](AGENTS.md)

本机调研原稿位于 `docs/research/`，已在 `.gitignore` 中默认排除，暂不纳入公开版本控制。
