# 设计边界与验证状态

本文为 AgentLoom 设计与实测边界的统一口径。与早期历史文档冲突时，以 [ADR-0003](../adr/0003-radical-simplicity-no-keys-no-admin.md) 及本文记录的实际验证结果为准。

## 当前已验证与未验证边界

- **已真机验证**：
  - macOS (arm64)：4-Crate Rust 测试、前端 `tsc` / 单测 / 构建、`scripts/repo_check.py` 门禁、`AgentLoom.app` / `.dmg` 一体化启动器冷启动、真实局域网 IPv4 识别、内嵌 WebUI 局域网直访、mDNS 自环过滤、跨版本协议协商单测与集成测试、安全 JSONL 写回与写前快照回滚。
  - Windows 11 (x64)：全工作区原生 Rust 测试、Release 内嵌 WebUI `loom.exe` 与 `AgentLoom.exe` 启动器、Mac ↔ Windows 跨家庭子网双向 HTTP 同步与局域网 WebUI 直访。
- **尚未真机验证**：
  - Linux 无头与桌面端实机运行；
  - Android APK（Tauri Mobile）与 Termux 交叉编译包实机运行；
  - 真实生产第三方 Agent（Prime Agent / Codex / Qoder / WorkBuddy 等）逐版本生产数据的采集与原生续聊。

## 兼容能力与安全边界

- 国内外平台清单是调研范围，不是硬编码预设列表。内核不内置任何厂商路径或产品预设，每个来源均通过声明式 Adapter YAML 与有界只读检查按需接入。
- 自动检查只提供候选，不将任何来源自动标记为安全，也不能保证完整脱敏；SQLite 混密钥库必须坚持字段/表级白名单投影，绝不直接拷贝原始数据库文件。
- 可选安全写回（`materialize`）默认仅输出透明 JSONL 接力文件，强制经过写前快照（`RollbackVault`）与运行中进程排队屏障（`ApplyCoordinator`）；运行中的进程、终端与内存状态不靠文件同步迁移。
- 跨异构操作系统环境仅同步锁文件指纹与本机重建预览命令，绝不跨端搬运二进制虚拟环境或可执行脚本。
