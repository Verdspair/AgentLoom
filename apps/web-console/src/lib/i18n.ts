import { useConsoleStore, type LocalePreference } from "../store/consoleStore";

export type ResolvedLocale = "zh-CN" | "en";

export const MESSAGES = {
  "zh-CN": {
    "nav.sessions": "会话",
    "nav.devices": "设备",
    "nav.sources": "同步内容",
    "nav.settings": "设置",
    "shell.connected": "已连接",
    "shell.disconnected": "服务未连接",
    "shell.disconnectedBanner": "未连接到本机 AgentLoom 服务，请确认后台服务正在运行。",
    "shell.demoData": "演示数据",
    "shell.serviceRunning": "本机服务运行中",
    "shell.clickReconnect": "点击重新连接本机服务",
    "shell.reconnectedTitle": "已重新连接本机服务",
    "shell.reconnectFailedTitle": "连接失败",
    "shell.reconnectFailedDetail": "请确认 AgentLoom 后台服务正在运行",
    "shell.toggleTheme": "切换主题",
    "shell.switchToLight": "切换到浅色",
    "shell.switchToDark": "切换到深色",
    "common.sync": "同步",
    "common.syncing": "同步中",
    "common.copy": "复制",
    "common.copied": "已复制",
    "common.save": "保存",
    "common.saving": "保存中...",
    "common.cancel": "取消",
    "common.delete": "删除",
    "common.edit": "编辑",
    "common.close": "关闭",
    "common.retry": "重试",
    "common.chooseFolder": "选择文件夹",
    "common.choose": "选择",
    "common.pickDir": "选目录",
    "status.ready": "已同步",
    "status.queued_apply": "待生效",
    "status.forked": "有分叉",
    "status.blocked": "未连接",
    "platform.macos": "macOS",
    "platform.windows": "Windows",
    "platform.linux": "Linux",
    "platform.android-termux": "Android",
    "platform.android": "Android",
    "platform.ios": "iOS",
    "platform.unknown": "未知设备",
    "sessions.title": "会话",
    "sessions.tabList": "列表",
    "sessions.tabTimeline": "时间线",
    "sessions.groupByApp": "按应用",
    "sessions.groupByWorkspace": "按项目",
    "sessions.groupByTime": "按时间",
    "sessions.standaloneGroup": "独立会话",
    "sessions.standaloneLabel": "独立会话",
    "sessions.expandAll": "全部展开",
    "sessions.collapseAll": "全部收起",
    "sessions.savedAndSyncing": "已保存 {id} 并开始同步",
    "sessions.groupToday": "今天",
    "sessions.groupYesterday": "昨天",
    "sessions.groupEarlier": "更早",
    "sessions.detailTabSummary": "摘要",
    "sessions.detailTabFull": "完整记录",
    "sessions.backToList": "返回会话列表",
    "sessions.localDeviceBadge": "本机",
    "sessions.stepDoneAgents": "已接入 {count} 个 AI 工具",
    "sessions.stepDonePeers": "已连接 {count} 台设备",
    "sessions.conflictsModalTitle": "处理会话分叉",
    "sessions.resolveFork": "处理分叉",
    "sessions.moreActions": "更多操作",
    "sessions.restoreSnapshot": "恢复快照",
    "sessions.openSessionFromTimeline": "查看会话",
    "sessions.onlineCount": "{count} 台在线",
    "sessions.searchPlaceholder": "搜索会话...",
    "sessions.filterAllDevices": "全部设备",
    "sessions.filterAllAgents": "全部 AI 工具",
    "sessions.filterDeviceAria": "筛选设备",
    "sessions.filterAgentAria": "筛选 AI 工具",
    "sessions.clearFilters": "清除筛选",
    "sessions.noMatches": "没有匹配的会话",
    "sessions.emptyTitle": "还没有同步的会话",
    "sessions.stepAddAgent": "添加要同步的 AI 工具",
    "sessions.stepAddAgentBtn": "去添加",
    "sessions.stepConnectPeer": "连接局域网里的另一台设备",
    "sessions.stepConnectPeerBtn": "去连接",
    "sessions.nearbyFound": "已在同一 Wi-Fi 自动发现附近设备",
    "sessions.quickConnect": "一键连接",
    "sessions.quickConnectedToast": "已连接 {name} 并开始同步",
    "sessions.connectFailed": "连接失败",
    "sessions.connectFailedDetail": "请检查对方设备是否在线",
    "sessions.turns": "{count} 轮",
    "sessions.copyHandoff": "复制接力内容",
    "sessions.materialize": "写回本地",
    "sessions.refine": "模型提炼",
    "sessions.copiedHandoff": "已复制接力内容",
    "sessions.summary": "摘要",
    "sessions.highlights": "关键进展",
    "sessions.openTasks": "未完成事项",
    "sessions.noTimeline": "暂无每日进度记录",
    "sessions.copyResourceUri": "复制资源地址",
    "sessions.copyAll": "复制全部",
    "sessions.copiedClipboard": "已复制到剪贴板",
    "sessions.materializeTitle": "写回本地文件",
    "sessions.materializeTargetDir": "目标目录",
    "sessions.materializeTargetDirTip": "留空时默认写入工作区 .agentloom/handoffs 目录；写回前会自动保留快照，可随时恢复。",
    "sessions.materializeTargetPlaceholder": "选择或输入本地会话目录或项目目录",
    "sessions.materializeFilename": "文件名（可选）",
    "sessions.materializeFilenamePlaceholder": "agentloom-handoff.jsonl",
    "sessions.materializeFromPrefix": "来源路径前缀（可选）",
    "sessions.materializeToPrefix": "替换为本机路径前缀",
    "sessions.materializePathTip": "跨系统迁移时自动替换记录里的项目根路径并转换斜杠方向（例如 macOS 路径转为 Windows 路径）。",
    "sessions.materializeSubmit": "写回并备份快照",
    "sessions.materializeSubmitting": "写回中...",
    "sessions.materializeSuccess": "已安全写回本地（写前已自动备份快照）",
    "sessions.materializeFailed": "写回失败",
    "sessions.materializeFailedDetail": "请检查目标目录是否可写",
    "sessions.materializeWrittenPrefix": "已写入：",
    "sessions.materializeWrittenSuffix": "，可在「设置 → 存储与安全」一键还原。",
    "sessions.refineTitle": "模型提炼",
    "sessions.refineDisabledNotice": "摘要模型当前未开启，将使用本地摘要展示",
    "sessions.refineGoSettings": "去设置",
    "sessions.refinePreviewLabel": "将发送的精简内容预览",
    "sessions.refineConfirm": "我已确认上方内容不含敏感信息",
    "sessions.refineRun": "开始提炼",
    "sessions.refineRunning": "生成中...",
    "sessions.syncDone": "同步完成",
    "sessions.syncDetail": "推送 {pushed} · 拉取 {pulled}",
    "sessions.syncFailed": "同步失败",
    "devices.title": "设备",
    "devices.mobileBtn": "手机扫码",
    "devices.topologyBtn": "拓扑视图",
    "devices.listBtn": "列表视图",
    "devices.manualDiagnoseToggle": "自定义地址检测",
    "devices.hideDiagnose": "收起检测",
    "devices.localAddr": "本机地址",
    "devices.localDeviceFallback": "本机",
    "devices.otherNics": "其他网卡",
    "devices.copiedLocalAddr": "已复制本机地址",
    "devices.copiedUrl": "已复制 {url}",
    "devices.peerAddrPlaceholder": "输入对方地址，如 192.0.2.10:18790",
    "devices.peerNamePlaceholder": "备注名（可选）",
    "devices.connect": "连接",
    "devices.connecting": "连接中",
    "devices.discover": "发现设备",
    "devices.discoverLan": "发现局域网设备",
    "devices.discoveredTitle": "局域网发现 ({count})",
    "devices.reconnect": "重新连接",
    "devices.noPeers": "还没有添加其他设备",
    "devices.online": "在线",
    "devices.offline": "离线",
    "devices.compatMatch": "v{version}",
    "devices.compatCross": "v{version} · 兼容",
    "devices.compatIncompat": "v{version} · 版本不兼容",
    "devices.diagnose": "检测",
    "devices.removeAria": "移除 {name}",
    "devices.removedPeer": "已移除 {name}",
    "devices.addedPeer": "已连接 {name}",
    "devices.discoveredCount": "发现 {count} 台局域网设备",
    "devices.discoveredNone": "同一 Wi-Fi 下暂未发现其他设备",
    "devices.diagnosePlaceholder": "输入目标地址，如 192.0.2.10:18790",
    "devices.diagnoseStart": "开始检测",
    "devices.diagnoseRunning": "检测中...",
    "devices.diagnoseEmpty": "输入设备地址开始检测",
    "devices.mobileQrTitle": "手机扫码或浏览器直连",
    "devices.mobileQrTip": "手机与电脑连接同一 Wi-Fi 后，用手机相机扫描二维码即可免安装打开完整界面。",
    "devices.copyAddr": "复制地址",
    "devices.termuxTitle": "Termux 双向同步",
    "devices.termuxTip": "在 Android Termux 中运行该命令后，即可作为独立对等节点参与双向同步。",
    "devices.copyCmd": "复制命令",
    "devices.copiedCmd": "已复制命令",
    "devices.backToPeers": "返回设备列表",
    "devices.topologyEmpty": "暂无设备拓扑",
    "sources.title": "同步内容",
    "sources.tabAgents": "AI 工具",
    "sources.tabProjects": "项目与环境",
    "sources.customizeProject": "自定义路径与环境",
    "sources.collapseProject": "收起详情",
    "sources.skillsSectionTitle": "本机技能与命令快照（只读）",
    "sources.addAgent": "添加 AI 工具",
    "sources.addSessionBtn": "添加",
    "sources.backToList": "返回列表",
    "sources.wizardStep1": "1. 选择应用",
    "sources.wizardStep2": "2. 勾选会话范围",
    "sources.findLocalApps": "寻找本机 AI 应用",
    "sources.findingLocalApps": "正在寻找...",
    "sources.findLocalAppsTip": "仅在你点击后只读扫描系统常见应用数据目录，按通用对话结构识别，不上传任何数据，自动跳过登录凭据。",
    "sources.foundLocalAppsCount": "已在本机找到 {count} 个 AI 应用",
    "sources.noLocalAppsFound": "未自动找到含对话日志的目录，可以直接选择文件夹，或展开下方让 AI 帮配。",
    "sources.localAppStats": "{workspaces} 个工作区 · {sessions} 条会话",
    "sources.localAppStatsStandalone": "{sessions} 条独立会话",
    "sources.selectAppBtn": "下一步",
    "sources.orPickFolder": "或手动选择应用数据目录",
    "sources.aiAssistTip": "把协作指令发给你的 AI 助手：它会自动查出本机应用、工作区和会话，先与你讨论同步需求，确认后直接通过本机服务配好并开始同步。",
    "sources.aiAssistPreview": "查看指令",
    "sources.aiAssistHide": "收起指令",
    "sources.advancedSetupToggle": "进阶：手动编写 YAML 规则或复制 MCP 命令",
    "sources.backToApps": "重选应用",
    "sources.appDisplayName": "应用名称",
    "sources.dataDirLabel": "来源目录",
    "sources.syncPolicyLabel": "同步范围",
    "sources.syncPolicyAll": "同步此应用的全部会话",
    "sources.syncPolicyAllTip": "推荐：自动同步该应用的所有工作区与独立会话，包含以后新产生的会话。",
    "sources.syncPolicySelected": "只同步下方勾选的工作区 / 会话",
    "sources.syncPolicySelectedTip": "精准控制：只有勾选的工作区或会话会被采集和同步，其余内容绝不离开本机。",
    "sources.previewSummary": "发现 {workspaces} 个工作区、{standalone} 条独立会话（共 {total} 条）",
    "sources.previewEmpty": "暂未在该目录发现可识别的对话日志，可点击下方「源码微调」手动指定路径或格式，或返回重选目录。",
    "sources.manageScope": "同步范围",
    "sources.scopeBadgeAll": "全部会话",
    "sources.scopeBadgeSelected": "已选 {workspaces} 项目 / {sessions} 会话",
    "sources.saveAndSync": "保存并开始同步",
    "sources.scopeSaved": "已更新 {name} 的同步范围并开始同步",
    "sources.mobileWizardNotice": "手机端主要同步并查看电脑上的会话。若你在本机 Termux 中运行了 AI 工具，可下方直接复用规则或输入数据目录。",
    "sources.editYaml": "源码微调",
    "sources.emptyAgents": "还没有添加 AI 工具",
    "sources.sourceCountMeta": "{count} 个数据来源 · 更新于 {time}",
    "sources.sharedTitle": "从已连设备一键复用规则（{count}）",
    "sources.sharedMeta": "来自 {peer} · {count} 个数据来源",
    "sources.sharedTip": "仅共享不含本机路径与凭据的纯规则结构，导入后确认本机目录即可生效。",
    "sources.reuseBtn": "一键复用",
    "sources.reusedToastTitle": "已导入 {id} 规则",
    "sources.reusedToastDetail": "选择本机对应目录即可保存启用",
    "sources.inspectPlaceholder": "选择或输入 AI 工具的数据目录",
    "sources.scan": "扫描",
    "sources.scanning": "扫描中...",
    "sources.aiPromptTitle": "让 AI 助手帮我找并配好",
    "sources.copyPrompt": "复制协作指令",
    "sources.copiedPrompt": "已复制协作指令",
    "sources.editorDirPlaceholder": "数据目录（可选，留空沿用已有配置）",
    "sources.viewYaml": "YAML",
    "sources.viewForm": "表单",
    "sources.validate": "校验",
    "sources.dryRun": "预演",
    "sources.saveApply": "保存并启用",
    "sources.deletedToast": "已移除 {id}",
    "sources.noProjects": "还没有映射项目目录",
    "sources.syncModeTip": "默认仅同步历史会话与接力摘要；按需可开启锁文件环境差异检测或本机重建预览。",
    "sources.modeHistoryOnly": "仅同步历史会话",
    "sources.modeDiffAware": "含环境差异检测",
    "sources.modeLocalPrepare": "含本机环境预览",
    "sources.envDiff": "检查环境差异",
    "sources.envPrepare": "生成重建预览",
    "sources.noSkills": "暂无共享资产包",
    "settings.title": "设置",
    "settings.tabGeneral": "常规",
    "settings.tabStorage": "存储与安全",
    "settings.sectionModel": "摘要模型（可选）",
    "settings.sectionSnapshots": "写前快照历史",
    "settings.sectionCleanup": "安全空间清理",
    "settings.sectionService": "本机服务信息",
    "settings.sectionAppearance": "界面与语言",
    "settings.sectionDesktop": "桌面行为",
    "settings.language": "界面语言",
    "settings.languageTip": "切换控制台显示语言，默认跟随当前系统语言。",
    "settings.langSystem": "跟随系统",
    "settings.langZh": "简体中文",
    "settings.langEn": "English",
    "settings.theme": "外观主题",
    "settings.themeTip": "可固定浅色或深色主题，或随系统自动切换。",
    "settings.themeLight": "浅色",
    "settings.themeDark": "深色",
    "settings.themeSystem": "跟随系统",
    "settings.closeWindow": "关闭主窗口时",
    "settings.closeWindowTipMac": "关闭窗口后后台同步不会中断，随时可从顶部菜单栏图标重新打开。",
    "settings.closeWindowTipOther": "关闭窗口后后台同步不会中断，随时可从系统托盘图标重新打开。",
    "settings.closeDestroyMac": "关闭界面、保留在菜单栏",
    "settings.closeMinimizeMac": "最小化到程序坞",
    "settings.closeDestroyOther": "关闭界面、留在系统托盘",
    "settings.closeMinimizeOther": "最小化到系统托盘",
    "settings.linuxBrowser": "使用系统浏览器打开",
    "settings.linuxBrowserTip": "仅在 Linux 桌面环境生效：若内置渲染异常，可改用系统默认浏览器打开控制台。",
    "settings.noConflicts": "当前没有待处理的分叉冲突",
    "settings.conflictOpen": "有分叉",
    "settings.conflictResolved": "已处理",
    "settings.diffTurns": "对话",
    "settings.diffFile": "文件",
    "settings.diffConfig": "配置",
    "settings.forkOrigin": "分叉起点：第 {turn} 轮 · {summary}",
    "settings.branchLabel": "分支 {tag} · {label}",
    "settings.keepBoth": "保留两者",
    "settings.useBranchA": "使用分支 A",
    "settings.useBranchB": "使用分支 B",
    "settings.fuseHandoff": "合并接力内容",
    "settings.retainLabel": "写前快照保留数量",
    "settings.retainTip": "每次执行本地写回前自动备份目标文件原貌；超出上限的旧快照可一键清理，随时可恢复原目录。",
    "settings.retainSuffix": "份",
    "settings.noSnapshots": "还没有历史快照",
    "settings.restore": "恢复",
    "settings.restoredToast": "已恢复快照（恢复前已自动保存撤销快照）",
    "settings.diskUsageTitle": "本机空间占用",
    "settings.diskUsageTip": "统计当前设备 AgentLoom 数据目录中会话索引、写前快照与缓存对象的实际磁盘占用。",
    "settings.pruneSnapshots": "清理过期快照",
    "settings.pruneSnapshotsTip": "立即按保留上限清理超出数量的未锁定旧快照，不会删除已同步会话。",
    "settings.pruneDone": "清理完成，释放 {size}",
    "settings.archiveBeforeClean": "清理前保留精简摘要",
    "settings.cleanSelected": "清理选中项",
    "settings.noCleanup": "当前没有可清理的冗余数据",
    "settings.confirmCleanup": "确认清理",
    "settings.estimatedFree": "预计释放",
    "settings.enableModel": "启用摘要模型",
    "settings.enableModelTip": "默认关闭并直接使用本地规则摘要；开启后可在会话详情中手动触发 OpenAI 兼容模型提炼，每次发送前都会先预览确认。",
    "settings.baseUrl": "接口地址",
    "settings.baseUrlTip": "支持本机 Ollama / vLLM（http://127.0.0.1:...）或任意 HTTPS 的 OpenAI 兼容接口。",
    "settings.modelName": "模型名称",
    "settings.modelAlias": "显示名称",
    "settings.savedModel": "已保存摘要模型设置",
    "settings.clientType": "当前客户端",
    "settings.clientTypeTip": "设置项已自动按当前运行形态适配，仅显示本端可用功能。",
    "settings.clientDesktopMac": "macOS 桌面应用",
    "settings.clientDesktopWin": "Windows 桌面应用",
    "settings.clientDesktopLinux": "Linux 桌面应用",
    "settings.clientBrowserMobile": "移动端浏览器",
    "settings.clientBrowserDesktop": "桌面浏览器",
    "settings.daemonResources": "后台服务占用",
    "settings.daemonResourcesTip": "后台 loom 同步服务当前的实时内存与 CPU 占用。",
    "settings.daemonVersion": "服务版本",
    "settings.deviceId": "本机设备标识",
    "settings.deviceIdTip": "首次启动自动生成的本地持久标识，用于在局域网多台设备间去重与识别。",
    "settings.reconnectService": "重新连接本机服务",
    "settings.savedSuccess": "已保存设置",
    "settings.saveFailed": "保存失败",
    "chart.sessions": "会话与索引",
    "chart.snapshots": "写前快照",
    "chart.cache": "缓存对象",
    "chart.attachments": "附件"
  },
  en: {
    "nav.sessions": "Sessions",
    "nav.devices": "Devices",
    "nav.sources": "Sync Scope",
    "nav.settings": "Settings",
    "shell.connected": "Connected",
    "shell.disconnected": "Disconnected",
    "shell.disconnectedBanner": "Not connected to the local AgentLoom service. Make sure it is running.",
    "shell.demoData": "Demo Data",
    "shell.serviceRunning": "Local service running",
    "shell.clickReconnect": "Click to reconnect local service",
    "shell.reconnectedTitle": "Reconnected to local service",
    "shell.reconnectFailedTitle": "Connection failed",
    "shell.reconnectFailedDetail": "Make sure the AgentLoom background service is running",
    "shell.toggleTheme": "Toggle theme",
    "shell.switchToLight": "Switch to light theme",
    "shell.switchToDark": "Switch to dark theme",
    "common.sync": "Sync",
    "common.syncing": "Syncing",
    "common.copy": "Copy",
    "common.copied": "Copied",
    "common.save": "Save",
    "common.saving": "Saving...",
    "common.cancel": "Cancel",
    "common.delete": "Delete",
    "common.edit": "Edit",
    "common.close": "Close",
    "common.retry": "Retry",
    "common.chooseFolder": "Choose Folder",
    "common.choose": "Browse",
    "common.pickDir": "Browse",
    "status.ready": "Synced",
    "status.queued_apply": "Queued",
    "status.forked": "Forked",
    "status.blocked": "Offline",
    "platform.macos": "macOS",
    "platform.windows": "Windows",
    "platform.linux": "Linux",
    "platform.android-termux": "Android",
    "platform.android": "Android",
    "platform.ios": "iOS",
    "platform.unknown": "Unknown",
    "sessions.title": "Sessions",
    "sessions.tabList": "List",
    "sessions.tabTimeline": "Timeline",
    "sessions.groupByApp": "By App",
    "sessions.groupByWorkspace": "By Project",
    "sessions.groupByTime": "By Time",
    "sessions.standaloneGroup": "Standalone Sessions",
    "sessions.standaloneLabel": "Standalone",
    "sessions.expandAll": "Expand all",
    "sessions.collapseAll": "Collapse all",
    "sessions.savedAndSyncing": "Saved {id} and started syncing",
    "sessions.groupToday": "Today",
    "sessions.groupYesterday": "Yesterday",
    "sessions.groupEarlier": "Earlier",
    "sessions.detailTabSummary": "Summary",
    "sessions.detailTabFull": "Full Record",
    "sessions.backToList": "Back to Sessions",
    "sessions.localDeviceBadge": "This device",
    "sessions.stepDoneAgents": "{count} AI tool(s) configured",
    "sessions.stepDonePeers": "{count} device(s) connected",
    "sessions.conflictsModalTitle": "Resolve Session Forks",
    "sessions.resolveFork": "Resolve Fork",
    "sessions.moreActions": "More actions",
    "sessions.restoreSnapshot": "Restore Snapshot",
    "sessions.openSessionFromTimeline": "Open Session",
    "sessions.onlineCount": "{count} online",
    "sessions.searchPlaceholder": "Search sessions...",
    "sessions.filterAllDevices": "All devices",
    "sessions.filterAllAgents": "All agents",
    "sessions.filterDeviceAria": "Filter by device",
    "sessions.filterAgentAria": "Filter by agent",
    "sessions.clearFilters": "Clear filters",
    "sessions.noMatches": "No matching sessions",
    "sessions.emptyTitle": "No synced sessions yet",
    "sessions.stepAddAgent": "Add an agent to sync",
    "sessions.stepAddAgentBtn": "Add",
    "sessions.stepConnectPeer": "Connect another device on LAN",
    "sessions.stepConnectPeerBtn": "Connect",
    "sessions.nearbyFound": "Nearby devices discovered on this Wi-Fi",
    "sessions.quickConnect": "Connect",
    "sessions.quickConnectedToast": "Connected {name} and started syncing",
    "sessions.connectFailed": "Connection failed",
    "sessions.connectFailedDetail": "Check that the peer device is online",
    "sessions.turns": "{count} turns",
    "sessions.copyHandoff": "Copy Handoff",
    "sessions.materialize": "Write Locally",
    "sessions.refine": "Refine",
    "sessions.copiedHandoff": "Handoff copied to clipboard",
    "sessions.summary": "Summary",
    "sessions.highlights": "Highlights",
    "sessions.openTasks": "Open Tasks",
    "sessions.noTimeline": "No daily timeline entries yet",
    "sessions.copyResourceUri": "Copy MCP URI",
    "sessions.copyAll": "Copy All",
    "sessions.copiedClipboard": "Copied to clipboard",
    "sessions.materializeTitle": "Write Local JSONL",
    "sessions.materializeTargetDir": "Target Directory",
    "sessions.materializeTargetDirTip": "Leave blank to write into .agentloom/handoffs. A pre-write rollback snapshot is automatically saved.",
    "sessions.materializeTargetPlaceholder": "Choose or enter a local agent or project directory",
    "sessions.materializeFilename": "Filename (optional)",
    "sessions.materializeFilenamePlaceholder": "agentloom-handoff.jsonl",
    "sessions.materializeFromPrefix": "Source Path Prefix (optional)",
    "sessions.materializeToPrefix": "Replace With Local Prefix",
    "sessions.materializePathTip": "Automatically rewrites workspace path prefixes and slash styles across operating systems.",
    "sessions.materializeSubmit": "Write with Backup",
    "sessions.materializeSubmitting": "Writing...",
    "sessions.materializeSuccess": "Written safely with automatic rollback snapshot",
    "sessions.materializeFailed": "Write failed",
    "sessions.materializeFailedDetail": "Verify the target directory is writable",
    "sessions.materializeWrittenPrefix": "Written to: ",
    "sessions.materializeWrittenSuffix": ". Restore anytime in Settings → Storage & Safety.",
    "sessions.refineTitle": "Model Refinement",
    "sessions.refineDisabledNotice": "Summary model is off; local deterministic summary will be used",
    "sessions.refineGoSettings": "Open Settings",
    "sessions.refinePreviewLabel": "Sanitized preview to send",
    "sessions.refineConfirm": "I confirm the preview contains no sensitive data",
    "sessions.refineRun": "Refine",
    "sessions.refineRunning": "Refining...",
    "sessions.syncDone": "Sync complete",
    "sessions.syncDetail": "Pushed {pushed} · Pulled {pulled}",
    "sessions.syncFailed": "Sync failed",
    "devices.title": "Devices",
    "devices.mobileBtn": "Mobile QR",
    "devices.topologyBtn": "Topology",
    "devices.listBtn": "List View",
    "devices.manualDiagnoseToggle": "Test custom address",
    "devices.hideDiagnose": "Hide result",
    "devices.localAddr": "Local Address",
    "devices.localDeviceFallback": "This device",
    "devices.otherNics": "Other interfaces",
    "devices.copiedLocalAddr": "Local address copied",
    "devices.copiedUrl": "Copied {url}",
    "devices.peerAddrPlaceholder": "Peer address, e.g. 192.0.2.10:18790",
    "devices.peerNamePlaceholder": "Label (optional)",
    "devices.connect": "Connect",
    "devices.connecting": "Connecting",
    "devices.discover": "Discover",
    "devices.discoverLan": "Discover LAN Devices",
    "devices.discoveredTitle": "Discovered on LAN ({count})",
    "devices.reconnect": "Reconnect",
    "devices.noPeers": "No peer devices connected yet",
    "devices.online": "Online",
    "devices.offline": "Offline",
    "devices.compatMatch": "v{version}",
    "devices.compatCross": "v{version} · Compatible",
    "devices.compatIncompat": "v{version} · Incompatible",
    "devices.diagnose": "Test",
    "devices.removeAria": "Remove {name}",
    "devices.removedPeer": "Removed {name}",
    "devices.addedPeer": "Connected {name}",
    "devices.discoveredCount": "Found {count} LAN device(s)",
    "devices.discoveredNone": "No other devices found on this Wi-Fi",
    "devices.diagnosePlaceholder": "Target address, e.g. 192.0.2.10:18790",
    "devices.diagnoseStart": "Run Check",
    "devices.diagnoseRunning": "Checking...",
    "devices.diagnoseEmpty": "Enter a peer address to run diagnostics",
    "devices.mobileQrTitle": "Scan QR or Open in Mobile Browser",
    "devices.mobileQrTip": "Connect your phone to the same Wi-Fi and scan the QR code to open the full console with zero installation.",
    "devices.copyAddr": "Copy URL",
    "devices.termuxTitle": "Termux Two-Way Sync",
    "devices.termuxTip": "Run this command in Android Termux to join the LAN as a full peer node.",
    "devices.copyCmd": "Copy Command",
    "devices.copiedCmd": "Command copied",
    "devices.backToPeers": "Back to Devices",
    "devices.topologyEmpty": "No topology data yet",
    "sources.title": "Sync Scope",
    "sources.tabAgents": "AI Tools",
    "sources.tabProjects": "Projects & Env",
    "sources.customizeProject": "Paths & Environment",
    "sources.collapseProject": "Collapse",
    "sources.skillsSectionTitle": "Local Skills & Commands Snapshot (Read-only)",
    "sources.addAgent": "Add AI Tool",
    "sources.addSessionBtn": "Add",
    "sources.backToList": "Back",
    "sources.wizardStep1": "1. Pick App",
    "sources.wizardStep2": "2. Choose Scope",
    "sources.findLocalApps": "Find Local AI Apps",
    "sources.findingLocalApps": "Searching...",
    "sources.findLocalAppsTip": "Runs read-only only when clicked. Scans standard user app data folders for conversation logs, skips credentials, and keeps all data local.",
    "sources.foundLocalAppsCount": "Found {count} local AI app(s)",
    "sources.noLocalAppsFound": "No conversation logs detected automatically. Pick a folder directly or expand the options below.",
    "sources.localAppStats": "{workspaces} workspace(s) · {sessions} session(s)",
    "sources.localAppStatsStandalone": "{sessions} standalone session(s)",
    "sources.selectAppBtn": "Next",
    "sources.orPickFolder": "Or pick an app data folder manually",
    "sources.aiAssistTip": "Send this prompt to your AI assistant: it will discover local apps, workspaces, and sessions, discuss what you want synced, and apply the configuration directly once you confirm.",
    "sources.aiAssistPreview": "Preview",
    "sources.aiAssistHide": "Hide",
    "sources.advancedSetupToggle": "Advanced: Edit YAML rules manually or copy MCP command",
    "sources.backToApps": "Change App",
    "sources.appDisplayName": "App Name",
    "sources.dataDirLabel": "Data Folder",
    "sources.syncPolicyLabel": "Sync Scope",
    "sources.syncPolicyAll": "Sync all sessions from this app",
    "sources.syncPolicyAllTip": "Recommended: syncs all current and future workspaces and standalone sessions from this app.",
    "sources.syncPolicySelected": "Only sync checked workspaces / sessions below",
    "sources.syncPolicySelectedTip": "Granular control: unchecked workspaces and sessions are never captured or synced to other devices.",
    "sources.previewSummary": "Found {workspaces} workspace(s) and {standalone} standalone session(s) ({total} total)",
    "sources.previewEmpty": "No recognizable conversation logs found here. Click Edit YAML to customize matching rules, or go back to pick another folder.",
    "sources.manageScope": "Sync Scope",
    "sources.scopeBadgeAll": "All sessions",
    "sources.scopeBadgeSelected": "{workspaces} project(s) / {sessions} session(s)",
    "sources.saveAndSync": "Save & Sync",
    "sources.scopeSaved": "Updated sync scope for {name} and started syncing",
    "sources.mobileWizardNotice": "Mobile clients mainly browse sessions synced from your computers. If you run an AI tool in Termux, reuse a rule or enter its folder path below.",
    "sources.editYaml": "Edit YAML",
    "sources.emptyAgents": "No agents configured yet",
    "sources.sourceCountMeta": "{count} source(s) · Updated {time}",
    "sources.sharedTitle": "Reuse Rules from Connected Peers ({count})",
    "sources.sharedMeta": "From {peer} · {count} source(s)",
    "sources.sharedTip": "Only sanitized declarative YAML rules are shared—never local paths or credentials.",
    "sources.reuseBtn": "Reuse",
    "sources.reusedToastTitle": "Imported rule {id}",
    "sources.reusedToastDetail": "Choose your local directory to save and activate",
    "sources.inspectPlaceholder": "Choose or enter agent data directory",
    "sources.scan": "Scan",
    "sources.scanning": "Scanning...",
    "sources.aiPromptTitle": "Let AI find & configure for me",
    "sources.copyPrompt": "Copy Setup Prompt",
    "sources.copiedPrompt": "Setup prompt copied",
    "sources.editorDirPlaceholder": "Data directory (optional, keeps existing binding if blank)",
    "sources.viewYaml": "YAML",
    "sources.viewForm": "Form",
    "sources.validate": "Validate",
    "sources.dryRun": "Dry Run",
    "sources.saveApply": "Save & Enable",
    "sources.deletedToast": "Removed {id}",
    "sources.noProjects": "No workspace mappings yet",
    "sources.syncModeTip": "Defaults to session history only; optionally enable lockfile drift checks or local prepare previews.",
    "sources.modeHistoryOnly": "History Only",
    "sources.modeDiffAware": "Env Diff Aware",
    "sources.modeLocalPrepare": "Local Prepare Preview",
    "sources.envDiff": "Check Env Diff",
    "sources.envPrepare": "Preview Prepare",
    "sources.noSkills": "No shared asset packs yet",
    "settings.title": "Settings",
    "settings.tabGeneral": "General",
    "settings.tabStorage": "Storage & Safety",
    "settings.sectionModel": "Summary Model (Optional)",
    "settings.sectionSnapshots": "Pre-write Snapshots",
    "settings.sectionCleanup": "Safe Disk Cleanup",
    "settings.sectionService": "Local Service Info",
    "settings.sectionAppearance": "Interface & Language",
    "settings.sectionDesktop": "Desktop Behavior",
    "settings.language": "Language",
    "settings.languageTip": "Choose console language or follow your operating system language.",
    "settings.langSystem": "System",
    "settings.langZh": "简体中文",
    "settings.langEn": "English",
    "settings.theme": "Appearance",
    "settings.themeTip": "Switch between light, dark, or automatic system appearance.",
    "settings.themeLight": "Light",
    "settings.themeDark": "Dark",
    "settings.themeSystem": "System",
    "settings.closeWindow": "When closing window",
    "settings.closeWindowTipMac": "Background sync keeps running after closing the window; reopen anytime from the menu bar icon.",
    "settings.closeWindowTipOther": "Background sync keeps running after closing the window; reopen anytime from the system tray icon.",
    "settings.closeDestroyMac": "Close window, keep in menu bar",
    "settings.closeMinimizeMac": "Minimize to Dock",
    "settings.closeDestroyOther": "Close window, keep in system tray",
    "settings.closeMinimizeOther": "Minimize to system tray",
    "settings.linuxBrowser": "Open in system browser",
    "settings.linuxBrowserTip": "Linux desktop only: fall back to your default browser if embedded WebKit rendering has issues.",
    "settings.noConflicts": "No unresolved fork conflicts",
    "settings.conflictOpen": "Forked",
    "settings.conflictResolved": "Resolved",
    "settings.diffTurns": "Turns",
    "settings.diffFile": "Files",
    "settings.diffConfig": "Config",
    "settings.forkOrigin": "Fork origin: Turn {turn} · {summary}",
    "settings.branchLabel": "Branch {tag} · {label}",
    "settings.keepBoth": "Keep Both",
    "settings.useBranchA": "Use Branch A",
    "settings.useBranchB": "Use Branch B",
    "settings.fuseHandoff": "Merge Handoff",
    "settings.retainLabel": "Pre-write snapshot retention",
    "settings.retainTip": "Automatically backs up target files before every local write-back so you can restore anytime.",
    "settings.retainSuffix": "snapshots",
    "settings.noSnapshots": "No snapshots recorded yet",
    "settings.restore": "Restore",
    "settings.restoredToast": "Snapshot restored (an undo snapshot was saved first)",
    "settings.diskUsageTitle": "Local Disk Usage",
    "settings.diskUsageTip": "Actual disk space used by synced session indexes, pre-write snapshots, and cached objects on this device.",
    "settings.pruneSnapshots": "Prune Expired Snapshots",
    "settings.pruneSnapshotsTip": "Remove unpinned snapshots exceeding the retention limit without affecting synced sessions.",
    "settings.pruneDone": "Cleanup complete, freed {size}",
    "settings.archiveBeforeClean": "Keep compact summary before cleanup",
    "settings.cleanSelected": "Clean Selected",
    "settings.noCleanup": "No redundant files to clean up",
    "settings.confirmCleanup": "Confirm Cleanup",
    "settings.estimatedFree": "Estimated space freed",
    "settings.enableModel": "Enable Summary Model",
    "settings.enableModelTip": "Off by default (uses deterministic local summaries). When enabled, you can manually refine a session via an OpenAI-compatible endpoint after previewing outbound text.",
    "settings.baseUrl": "Base URL",
    "settings.baseUrlTip": "Supports local loopback endpoints (http://127.0.0.1:...) or any HTTPS OpenAI-compatible API.",
    "settings.modelName": "Model Name",
    "settings.modelAlias": "Display Label",
    "settings.savedModel": "Summary model settings saved",
    "settings.clientType": "Client Mode",
    "settings.clientTypeTip": "Settings automatically adapt to the current client environment.",
    "settings.clientDesktopMac": "macOS Desktop App",
    "settings.clientDesktopWin": "Windows Desktop App",
    "settings.clientDesktopLinux": "Linux Desktop App",
    "settings.clientBrowserMobile": "Mobile Browser",
    "settings.clientBrowserDesktop": "Desktop Browser",
    "settings.daemonResources": "Background Service",
    "settings.daemonResourcesTip": "Live memory and CPU footprint of the local loom background daemon.",
    "settings.daemonVersion": "Service Version",
    "settings.deviceId": "Local Device ID",
    "settings.deviceIdTip": "Persistent local identifier generated on first launch to deduplicate peers on LAN.",
    "settings.reconnectService": "Reconnect Local Service",
    "settings.savedSuccess": "Settings saved",
    "settings.saveFailed": "Save failed",
    "chart.sessions": "Sessions & Index",
    "chart.snapshots": "Snapshots",
    "chart.cache": "Cache",
    "chart.attachments": "Attachments"
  }
} as const;

export type MessageKey = keyof (typeof MESSAGES)["zh-CN"];

export function resolveLocale(
  pref: LocalePreference,
  navigatorLang?: string
): ResolvedLocale {
  if (pref === "zh-CN" || pref === "en") {
    return pref;
  }
  const lang = (
    navigatorLang ??
    (typeof navigator !== "undefined" ? navigator.language : "zh-CN")
  ).toLowerCase();
  return lang.startsWith("zh") ? "zh-CN" : "en";
}

export function translate(
  locale: ResolvedLocale,
  key: MessageKey,
  vars?: Record<string, string | number>
): string {
  const dict = MESSAGES[locale];
  let text: string = dict[key] ?? MESSAGES["zh-CN"][key] ?? key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) {
      text = text.replaceAll(`{${k}}`, String(v));
    }
  }
  return text;
}

export function useI18n() {
  const localePreference = useConsoleStore((s) => s.localePreference);
  const setLocalePreference = useConsoleStore((s) => s.setLocalePreference);
  const locale = resolveLocale(localePreference);
  const t = (key: MessageKey, vars?: Record<string, string | number>) =>
    translate(locale, key, vars);
  return { locale, localePreference, setLocalePreference, t };
}

export interface LocalizableDiagnosticStep {
  step: number;
  layerName: string;
  status: string;
  detail: string;
  suggestion?: string | null;
}

export function localizeDiagnosticStep(
  item: LocalizableDiagnosticStep,
  locale: ResolvedLocale
): LocalizableDiagnosticStep {
  if (locale === "en") {
    const enLayerMap: Record<string, string> = {
      "地址与 FakeIP 检查": "Address & FakeIP Check",
      "地址与域名解析": "Address & DNS Resolution",
      "TCP 连通性检测": "TCP Reachability"
    };
    return {
      ...item,
      layerName: enLayerMap[item.layerName] ?? item.layerName
    };
  }

  const zhLayerMap: Record<string, string> = {
    "Address & FakeIP Check": "地址与代理检测",
    "Address & DNS Resolution": "地址与域名解析",
    "TCP Reachability": "局域网连通性检测"
  };

  let detail = item.detail;
  let m: RegExpExecArray | null;
  if ((m = /^Direct numeric LAN address (.+)$/.exec(detail))) {
    detail = `已识别为直连局域网地址 ${m[1]}`;
  } else if ((m = /^Mesh VPN \/ overlay address (.+) \(e\.g\. Tailscale\/CGNAT\)$/.exec(detail))) {
    detail = `已识别为组网覆盖地址 ${m[1]}（如 Tailscale）`;
  } else if ((m = /^Resolved '(.+)' -> (.+)$/.exec(detail))) {
    detail = `已将「${m[1]}」解析为 ${m[2]}`;
  } else if ((m = /^Address (.+) falls inside 198\.18\.0\.0\/15 FakeIP range$/.exec(detail))) {
    detail = `地址 ${m[1]} 落入 198.18.0.0/15 代理虚拟网段（FakeIP），已被代理接管`;
  } else if ((m = /^Connected to (.+) in (\d+) ms$/.exec(detail))) {
    detail = `已连上 ${m[1]}，响应耗时 ${m[2]} ms`;
  } else if ((m = /^Failed to reach (.+?): (.+)$/.exec(detail))) {
    const rawReason = m[2].toLowerCase();
    const zhReason = rawReason.includes("timed out")
      ? "连接超时"
      : rawReason.includes("refused")
        ? "连接被拒绝（对方服务可能未启动）"
        : rawReason.includes("unreachable")
          ? "网络不可达"
          : m[2];
    detail = `无法连通 ${m[1]}：${zhReason}`;
  } else if ((m = /^Could not parse or resolve '(.+)'$/.exec(detail))) {
    detail = `无法识别或解析地址「${m[1]}」`;
  }

  let suggestion = item.suggestion;
  if (suggestion) {
    if (suggestion.includes("fake-ip-filter")) {
      suggestion = "请在代理软件的 FakeIP 排除列表中放行局域网地址，或直接改填对方的局域网 IP。";
    } else if (suggestion.includes("firewall allows TCP 18790")) {
      suggestion = "请确认对方已打开 AgentLoom 且防火墙放行局域网 18790 端口；若在公共或校园网（开启了终端隔离），可改连个人热点或 Tailscale / ZeroTier 组网地址。";
    } else if (suggestion.includes("Copy the peer's Local Address")) {
      suggestion = "请从对方「设备」页直接复制本机地址（如 IP:18790），或检查局域网域名解析。";
    }
  }

  return {
    ...item,
    layerName: zhLayerMap[item.layerName] ?? item.layerName,
    detail,
    suggestion
  };
}

export function localizeDaemonMessage(raw: string, locale: ResolvedLocale): string {
  const trimmed = raw.trim();
  if (!trimmed) {
    return trimmed;
  }
  const lower = trimmed.toLowerCase();
  if (locale === "zh-CN") {
    if (lower.includes("cannot add this local device as its own peer")) {
      return "不能将当前设备添加为对端设备";
    }
    if (lower.includes("timed out") || lower.includes("timeout")) {
      return "连接超时，请确认对方设备在线且防火墙已放行局域网 18790 端口";
    }
    if (lower.includes("connection refused") || lower.includes("econnrefused")) {
      return "连接被拒绝，请确认 AgentLoom 服务正在运行";
    }
    if (lower.includes("invalid url") || lower.includes("invalid peer url")) {
      return "设备地址格式不正确，例如 http://192.0.2.10:18790";
    }
    if (lower.includes("directory path cannot be empty")) {
      return "请先选择或输入目录路径";
    }
    if (lower.includes("root is not accessible")) {
      return "无法访问该目录，请检查路径是否存在或当前账户是否有读取权限";
    }
    if (lower.includes("root is not an ordinary directory")) {
      return "所选路径不是普通文件夹（例如选中了文件或符号链接），请选择真实数据目录";
    }
    if (lower.includes("sensitive-name rule")) {
      return "该目录名称命中敏感凭据保护规则，为保护隐私已自动跳过";
    }
    if (lower.includes("root changed during resolution")) {
      return "目录在解析过程中发生变化，请重试";
    }
    if (lower.includes("time limit")) {
      return "扫描超时，建议选择更具体的子目录";
    }
    if (lower.includes("inspection failed")) {
      return "目录扫描失败，请确认路径存在且可读";
    }
    return trimmed;
  }

  if (trimmed.includes("本机服务暂不可达")) {
    return "Local service is currently unreachable";
  }
  if (trimmed.includes("非 JSON 响应")) {
    return "Target did not return a valid AgentLoom JSON response";
  }
  if (trimmed.includes("请求失败")) {
    return trimmed.replace("Daemon 请求失败", "Service request failed").replace("请求失败", "Request failed");
  }
  return trimmed;
}

export function localizeSyncScope(scope: string, locale: ResolvedLocale): string {
  const lower = scope.trim().toLowerCase();
  if (lower === "global") {
    return locale === "en" ? "Global" : "全局";
  }
  if (lower === "workspace") {
    return locale === "en" ? "Workspace" : "当前项目";
  }
  return scope;
}
