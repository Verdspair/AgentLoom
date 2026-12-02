# AgentLoom

**Local-first synchronization and handoff for multi-agent workflows**

AgentLoom 是一个规划中的开源工具，用于在个人和小团队设备间同步经授权的 Agent 会话、项目资产和工作进度。优先支持局域网、离线工作和回网后同步；macOS、Windows 和 Android 为目标平台，Linux 也在设计范围内。

> 当前状态：**设计阶段，尚未实现、安装或完成跨设备验收**。文档中的命令与界面均为设计草案，不代表现有功能。不同 Agent 的读取和原生续聊能力必须按产品、版本及平台实测，不承诺通用原生恢复。

## 主要能力规划

- 一个控制台查看已授权的设备、Agent、会话、同步状态和项目；支持搜索、分支、回滚和进度接力。
- 无厂商硬编码内核；通过 AI 辅助、图形向导或手动规则添加 Agent。发现和提取能力受限于具体产品与权限。
- 单设备交接及多设备离线并行：经验证的兼容场景可自动应用；其他情况保留分支或人工接力。
- 局域网设备发现及配对、离线队列、可选常开密文副本；后续评估跨网传输。
- 项目与全局 Skills、Rules、Prompt 资产同步；根据锁文件和本机授权准备环境。
- 安卓管理界面及 Termux CLI 接入为规划目标，安装便捷性和后台可靠性需要实测。
- 本地进度时间线、可选模型摘要、资产清理、配置溯源及可配置通知与触发器。

## 文档

- [设计边界与验证状态](docs/architecture/00-boundaries.md) · [总体架构](docs/architecture/01-system-overview.md)
- [同步与适配](docs/architecture/02-sync-and-adapters.md)
- [管理员和安全](docs/architecture/03-security-and-admin-key.md)
- [设备互联和 Android](docs/architecture/04-networking-and-devices.md)
- [图形管理台](docs/architecture/05-gui-console-spec.md)
- [Adapter 规范](docs/specs/adapter-schema.md) · [UHL 接力规范](docs/specs/uhl-handoff-schema.md)
- [架构决策](docs/adr/0001-key-decisions.md) · [路线图](docs/roadmap.md) · [协作规则](AGENTS.md)

本机调研原稿位于 `docs/research/`，暂不纳入公开版本控制。公开前需逐份人工审查和脱敏，不能依赖忽略规则或自动扫描保证安全。
