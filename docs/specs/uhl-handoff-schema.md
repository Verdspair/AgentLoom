# AgentLoom 通用接力层（UHL）v1.0

> **现行修订说明**：访问控制已按 [ADR-0003](../adr/0003-radical-simplicity-no-keys-no-admin.md) 移除工作区 RBAC 角色与密文解封仪式；UHL v1.0 记录格式、RFC 8785 JCS 确定性 ID、本地 MCP 暴露与文末可选安全写回（Materialize JSONL）均为现行规范。

本文定义 `UhlHandoffBlock`（统一进度接力积木）的 Universal Handoff Layer（UHL）公开数据契约。其许可输入可来自 `TextLogBlock`、`SqliteSliceBlock`、`WorkspaceAssetBlock`、`AgentGraphBlock` 或结构化手工记录。UHL 让不同 Agent 阅读同一份已批准的工作进度，**不**迁移厂商内部状态，不表示可以原生续聊，也不授予执行或恢复权。本文中的工作区、实体、时间、路径、服务及接力数据均为虚构。文中的参考链接和标准接口标记不是采集目标。

参阅：[系统总览](../architecture/01-system-overview.md)、[同步与适配器](../architecture/02-sync-and-adapters.md)、[安全与管理密钥](../architecture/03-security-and-admin-key.md)、[适配器声明式规格](adapter-schema.md)。文中的“必须”“不得”是互操作与安全要求。

## 1. 权威来源与发布边界

1. `loom inspect` 可以预览采集范围；`loom adapter` 负责适配器生命周期和受控提取。适配器只向 UHL 提供经过许可的、字段级允许列表限定的逻辑导出。`loom daemon` 验证并封存不可变的 **Workspace Checkpoint**。这里的“封存 checkpoint”指架构层的清单及其许可对象；同名的 UHL `WorkspaceCheckpoint` 仅是该清单的 UHL 摘要，不是还原所需的对象清单。
2. `loom daemon` 是 UHL 的唯一权威物化者。它只读取经验证、在工作区且对受众获准的封存 checkpoint 及其引用对象。UHL 提取不得直读厂商 live DB、原始数据库或数据库副本，不得读取当前工作树、任意文件、shell 历史、凭据存储，不得以“仅本机”为跳过审查的理由。无可用逻辑导出时，只能发布经许可并纳入封存 checkpoint 的结构化手工记录，或报告不可用。
3. `catalog.sqlite` 是唯一派生目录，不是事实来源，也不作为设备间复制载荷。`loom daemon` 在其中以同一事务发布一个 `(workspaceId, checkpointRef, derivation)` 的经验证主记录批次以及索引。消费者只读已提交的同一批次，不混用不同 checkpoint 或策略视图。事务提交后才在 EventBus 发出变更信号；事件不是事实来源，不含正文、密钥或原始路径。重复、延迟或丢失事件都允许，消费者必须重新查询获授权的目录视图，不能用事件重放或本地缓存绕过撤销。目录可从仍获准的不可变 checkpoint 重建。
4. `loom sync` 可转运符合工作区策略的封存对象及加密载荷；接收端校验后才可物化获授权的 UHL。`loom mcp`、GUI 及显式导出均从同一目录读，不另建权威索引。

`Owner`、`Member`、`Viewer` 仅在已绑定本地身份、拥有该工作区及该内容的读许可时能读明文。`Owner` 的管理权、`Member` 的贡献权不通过 UHL MCP 暴露；`Viewer` 不得用查询改变状态。`Blind Vault` 只接触 ciphertext，不得到解密钥、明文 UHL、明文索引、MCP 资源或 Markdown 投影。设备配对、在本机运行及知道 ID 都不是读取授权。发现、查询、逐页读取、导出及调用外部润色前都必须重新检查授权。RBAC 之外，还必须做字段级内容筛选：无权记录不可借由条目数、错误、引用、缺失原因、事件或日志泄露。

## 2. 通用编码、标识与路径

- JSON 使用 UTF-8，不接受重复成员名、孤立代理项、无效编码或非 JSON 数值。所有实体必须先通过本文 JSON Schema，再通过文中的语义规则。`Time` 还须验证真实公历日期和 UTC 时间（固定毫秒，秒 `00`–`59`）；窗口的 `from` 不得晚于 `to`。`complete` 只指获授权且已声明的来源范围，不保证历史全量、跨源原子性、环境可用或恢复成功。`partial` 表示已知存在缺口；`unknown` 表示无法判定。JSON 空数组表示该视图未列出项目，不能脱离完整度推断源没有项目。未知的可选值省略，不用空串、编造值或 `null` 补齐。
- `version` 固定为 `1.0`，`kind` 区分四种契约。发布方不得向四种主记录插入未知字段或任意 `x-*`。消费者遇到不支持的 `kind`、`version` 或结构须拒绝解释及投影，不得把它当成兼容成功；未来扩展可用主记录以外、经协商的独立命名空间。
- `workspaceId` 是工作区 ID，使用与 `rootId` 相同的 ASCII 标识语法；`checkpointRef` 是该工作区已封存清单的架构层引用，而不是 UHL 对象的 `id`。`sourceRef`、会话、分支、事件、证据和清单等不透明引用由受控导出颁发，不得包含凭据、绝对路径或账号信息。引用在同一工作区内解释；除明确的架构层清单引用外，UHL 记录内的所有互引必须限定在同一 checkpoint 和同一派生视图。解析引用仍须授权；不得用引用形成通用存储下载端点。
- `derivation` 是不可变提取配方及有效可见策略视图的引用。`recipeVersion` 必须覆盖提取、格式化、截断、基准及标准化规则；`policyRef` 区分足以改变可见内容的有效策略视图，不包含身份属性、秘密或敏感规则正文。不得为重建而复用内容不同的配方版本或策略引用。一个批次内派生标记一致。
- 每个主记录的 `id` 为 `sha256:` 加 64 位小写十六进制：删除**顶层** `id`，用 [RFC 8785（JCS）](https://www.rfc-editor.org/rfc/rfc8785) 序列化剩余整个对象，对其 UTF-8 字节取 SHA-256。`kind`、`workspaceId`、`checkpointRef`、`derivation` 均在散列范围内。RFC 8785 只规范对象键与编码，不重排数组，也不做 Unicode 归一化。上述主记录互引是单向的：`SessionDigest` 可引用 `TaskGraph`，`WorkspaceCheckpoint` 可引用 `EnvFingerprint`；四者都引用架构层 `checkpointRef`，不互相回指生成的 `id`。先物化被引用的主记录，再计算引用方 ID。
- `taskId` 基于已许可的稳定任务逻辑键 `sourceKey`，其值是 `H({"domain":"agentloom/uhl/v1/task","workspaceId":W,"sourceKey":K})`。修订 ID `revisionId` 是 `H({"domain":"agentloom/uhl/v1/task-revision","workspaceId":W,"taskId":T,"sourceRef":S})`，其中 `S` 标识一个不可变任务修订证据；`H` 是上述 `sha256:` JCS 算法。任务键取自受控导出，仅在本地用于派生，不由标题、可变位置或字符串相似度推测。相同任务可跨 checkpoint 沿用 `taskId`，同一修订可沿用 `revisionId`；可见修订内容仍受各自策略裁剪。若来源没有稳定键或无法区分修订，不得合造任务历史。

### 2.1 `PathRef`

路径只能是 JSON 对象 `{"rootId":"sample-project","segments":["docs","nebula-guide.md"]}`。`rootId` 是工作区内的 ASCII 小写逻辑标识（`[a-z][a-z0-9-]{0,63}`），不是盘符、绝对路径或 URL；空数组指根本身。最多 64 段，每段最多 255 个 Unicode 标量。`segments` 中每项是一个原样路径段，不是 glob、变量、URI 编码或转义语法。不得将各段拼成另一个路径语法后再解析，或修改大小写、归一化 Unicode、执行 URL 解码；例如 `%2e%2e` 若存在仅是字面文件名。Schema 拒绝空段、`.`、`..`、NUL、控制字符、`/`、反斜线及冒号；因此 UNC/设备前缀与盘符不可表示。平台特有限制不改写到通用语法中。

实际根目录只存在于目标设备的本地根映射，绝对路径不得写进 UHL、MCP 响应或导出。映射只能由明确授权的本地工作区配置提供；解析时须逐段验证目标平台的保留设备名、尾随点或空格、总长、不可编码字符、大小写/Unicode 折叠碰撞和根目录边界。须拒绝可能离开受管根的符号链接、重解析点或竞态；目标不能原样安全表示时把路径标记为不可用，不改名、不自动迁移。成功解析 `PathRef` 不会授予打开文件或执行权限。

## 3. 零 LLM 的确定性提取

以下规则适用于全部主记录，即使没有模型、网络、MCP Host 或投影文件也能运行：

1. **定输入。** 固定已验证的 checkpoint 内容、逻辑导出的格式与版本、已登记的提取配方和有效策略。允许的输入只有结构化事件、白名单事实、固定仓库/文件清单、锁文件摘要、结构化用户记录，及策略明确许可的少量摘录；无来源不生成事实。
2. **筛选再派生。** 先校验类型、来源、对象完整性、许可和内容策略；未知字段丢弃。原始消息全文、工具原始输出、环境变量值、连接串、密钥、cookie、会话令牌以及来源绝对路径不得进入主记录。文本自由字段同样适用内容策略，不得因位于白名单字段便原样照传。缺少可信校验、无法可靠裁剪或不能证明来源获准时，省略记录或阻止该批次发布。不要把哈希、编码或模板展开当成秘密脱敏。`secretNames` 仅能列出经批准的凭据占位名称，不能从实际凭据环境采集，也不能含值。
3. **只映射，不猜测。** 以版本化规则映射结构字段；目标、决定和待处理问题只能来自明确标注的观察/用户记录或获准摘录。不得从自然语言猜任务完成、负责人或目标。适配器支持的确定性转换可裁剪固定长度的安全摘要，不得从推测补足事实或把工具退出码当成任务完成。默认不存在嵌入模型、聊天模型、联网搜索或其他会改变结果的调用。
4. **标明来源。** 每条带 `provenance` 的记录保留来源引用、`origin` 和完整度；仅在封存证据内有可信时间时填 `observedAt`。`observed` 指材料直接记录的事实，`user_declared` 是用户声明，`structural_derivation` 是版本化规则派生。无单独来源的固定类型、ID、结构关系以及 `EnvFingerprint` 的 `os`、`arch` 继承所在记录的来源；对应来源不明时只能发布 `unknown` 或省略适用的可选值。时钟、平台顺序、扫描次序、访问账号、随机数、SQLite 行号及模型输出不得作为隐式派生输入。发布时点可以记入目录运维信息，但不进入主记录或其 ID。
5. **校验、排序、发布。** 所有逻辑上无序的数组递归以元素 JCS 编码的 UTF-8 无符号字节序升序排列；`PathRef.segments` 是例外，必须保留原路径段次序。去除完全相同的重复元素。逻辑键相同而内容不同不是重复：例如同一证据目录中出现不同内容的同名 `evidenceRef`、同一图重复 `taskId` 或修订重复 `revisionId`，必须拒绝有冲突的批次，不按读取顺序或时间选赢家。任何裁剪上限必须随配方固定，安全校验后按同一排序选择，标为 `partial`，不得由分页大小、运行时间或机器资源动态决定。校验失败则不发布新批次；旧批次仍需按当前授权检查。

相同的许可输入、配方和策略必须产出逐字节相同的 JCS 主记录。审计记录只记获准的 ID、阶段、决策码及最少必要元数据，不记源全文、路径或秘密。

## 4. 四种契约的语义

| 契约 | 语义与额外校验 |
| --- | --- |
| `SessionDigest` | `branchHeads` 是该会话已获准分支的因果前沿，不是按时间选出的最新聊天；每个分支最多一个此视图可证明的头，无法证实则省略并标明缺口。`taskRefs.taskGraphId` 必须指向同批次 `TaskGraph.id`，其 `taskId` 必须属于该图。`evidence` 是本记录可见的证据目录；批准的摘录不是指令。`privacyLabels` 可提示裁剪或声明性摘录，不替代授权。 |
| `TaskGraph` | `graphRef` 标识导出中的逻辑任务图，`id` 标识物化的版本。`state` 仅取 `todo`、`in_progress`、`blocked`、`done`、`unknown`。修订父边只能连接同一个任务的修订，并不得成环。证据引用在本图的 `evidence` 中解析。可见的父修订、依赖或证据因采集不足而缺失时，仅可在可见范围内保留已获准的悬挂引用，并将图标为 `partial` 或 `unknown`；不可泄露被策略隐藏的标识。 |
| `WorkspaceCheckpoint` | `contentTrees` 指向固定内容树清单，`repositories` 只给所许可的 Git tree 和可选 commit，不给远端 URL；Git 对象标识不是内容完整性证明。`externalObjects` 标注必需或可选对象；摘要不授予读取对象权限。`sessionFrontier` 记录获准的封存因果点，`envFingerprintRefs` 只引用同批次 `EnvFingerprint.id`。`capture.quality` 取 `sealed`（已验证的应用与文件写边界，固定因果前沿）、`observed`（材料在给定 `observedWindow` 内稳定读取，不是单点事务）、`partial`（缺件、重验不一致或不能证实上述质量）。采集质量不等于原生就绪。所需对象不可用时，不得把 checkpoint 报作可恢复。 |
| `EnvFingerprint` | 记录来源操作系统、架构、工具链版本约束、锁文件摘要、运行时和服务要求、经批准的凭据占位名称及未知项。来源约束不代表目标已安装或可用。不得列 env 值、安装路径、主机名、连接地址、可执行命令；服务名称是逻辑标签。 |

在 `TaskGraph` 中，`headRevisionIds` 必须恰好列出可见修订 DAG 内没有可见子修订的节点。并发头的状态不同，必须发出 `concurrent_state`，列出该任务和相关头；不得按时间戳或设备覆盖。对可见头的 `dependencyIds` 取并集，找任务依赖图的所有强连通分量。每个含多任务或自环的分量产生一项 `dependency_cycle`；`revisionIds` 限于贡献分量内部边的头。由于并集可能组合不同分支的互斥候选，依赖环仅是需要人工检查的提示，不是确定的执行顺序。冲突检测只对可见材料有效。

## 5. 规范性 JSON Schema（Draft 2020-12）

下列是一个自包含文档；根 `oneOf` 接受任一主记录。单个契约可通过 `urn:agentloom:schema:uhl:v1#/$defs/SessionDigest`、`…#/$defs/TaskGraph`、`…#/$defs/WorkspaceCheckpoint` 或 `…#/$defs/EnvFingerprint` 验证。实现应本地注册该文档，`$id` 是标识符而非下载地址。第 2–4 节的权限、语义、排序、时间与散列校验独立于 JSON Schema，不得省略。

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "urn:agentloom:schema:uhl:v1",
  "title": "AgentLoom Universal Handoff Layer 1.0",
  "oneOf": [
    {"$ref": "#/$defs/SessionDigest"},
    {"$ref": "#/$defs/TaskGraph"},
    {"$ref": "#/$defs/WorkspaceCheckpoint"},
    {"$ref": "#/$defs/EnvFingerprint"}
  ],
  "$defs": {
    "OpaqueRef": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "pattern": "^[A-Za-z0-9][A-Za-z0-9._~-]{0,127}(?![\\s\\S])"
    },
    "Digest": {"type": "string", "minLength": 1, "maxLength": 71, "pattern": "^sha256:[0-9a-f]{64}(?![\\s\\S])"},
    "RootId": {"type": "string", "minLength": 1, "maxLength": 64, "pattern": "^[a-z][a-z0-9-]{0,63}(?![\\s\\S])"},
    "Label": {"type": "string", "minLength": 1, "maxLength": 128},
    "Text": {"type": "string", "minLength": 1, "maxLength": 4000},
    "Segment": {
      "type": "string",
      "minLength": 1,
      "maxLength": 255,
      "pattern": "^(?!\\.{1,2}(?![\\s\\S]))[^/\\\\:\\u0000-\\u001F\\u007F-\\u009F]+(?![\\s\\S])"
    },
    "PathRef": {
      "type": "object",
      "properties": {
        "rootId": {"$ref": "#/$defs/RootId"},
        "segments": {"type": "array", "items": {"$ref": "#/$defs/Segment"}, "maxItems": 64}
      },
      "required": ["rootId", "segments"],
      "additionalProperties": false
    },
    "Time": {
      "type": "string",
      "minLength": 1,
      "maxLength": 24,
      "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\\.[0-9]{3}Z(?![\\s\\S])",
      "format": "date-time"
    },
    "Window": {
      "type": "object",
      "properties": {"from": {"$ref": "#/$defs/Time"}, "to": {"$ref": "#/$defs/Time"}},
      "required": ["from", "to"],
      "additionalProperties": false
    },
    "Coverage": {"type": "string", "enum": ["complete", "partial", "unknown"]},
    "Provenance": {
      "type": "object",
      "properties": {
        "sourceRef": {"$ref": "#/$defs/OpaqueRef"},
        "origin": {
          "type": "string",
          "enum": ["observed", "user_declared", "structural_derivation"]
        },
        "observedAt": {"$ref": "#/$defs/Time"},
        "completeness": {"$ref": "#/$defs/Coverage"}
      },
      "required": ["sourceRef", "origin", "completeness"],
      "additionalProperties": false
    },
    "TextFact": {
      "type": "object",
      "properties": {"text": {"$ref": "#/$defs/Text"}, "provenance": {"$ref": "#/$defs/Provenance"}},
      "required": ["text", "provenance"],
      "additionalProperties": false
    },
    "Evidence": {
      "type": "object",
      "properties": {
        "evidenceRef": {"$ref": "#/$defs/OpaqueRef"},
        "category": {
          "type": "string",
          "enum": [
            "checkpoint_fact",
            "structured_event",
            "approved_excerpt",
            "user_note"
          ]
        },
        "summary": {"$ref": "#/$defs/Text"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["evidenceRef", "category", "provenance"],
      "additionalProperties": false
    },
    "Derivation": {
      "type": "object",
      "properties": {
        "recipeId": {"$ref": "#/$defs/OpaqueRef"},
        "recipeVersion": {"$ref": "#/$defs/OpaqueRef"},
        "policyRef": {"$ref": "#/$defs/OpaqueRef"}
      },
      "required": ["recipeId", "recipeVersion", "policyRef"],
      "additionalProperties": false
    },
    "Envelope": {
      "type": "object",
      "properties": {
        "version": {"const": "1.0"},
        "id": {"$ref": "#/$defs/Digest"},
        "workspaceId": {"$ref": "#/$defs/RootId"},
        "checkpointRef": {"$ref": "#/$defs/OpaqueRef"},
        "derivation": {"$ref": "#/$defs/Derivation"},
        "completeness": {"$ref": "#/$defs/Coverage"},
        "provenance": {"type": "array", "items": {"$ref": "#/$defs/Provenance"}, "minItems": 1}
      },
      "required": [
        "version",
        "id",
        "workspaceId",
        "checkpointRef",
        "derivation",
        "completeness",
        "provenance"
      ]
    },
    "SessionHead": {
      "type": "object",
      "properties": {
        "branchRef": {"$ref": "#/$defs/OpaqueRef"},
        "eventRef": {"$ref": "#/$defs/OpaqueRef"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["branchRef", "eventRef", "provenance"],
      "additionalProperties": false
    },
    "TaskPointer": {
      "type": "object",
      "properties": {"taskGraphId": {"$ref": "#/$defs/Digest"}, "taskId": {"$ref": "#/$defs/Digest"}},
      "required": ["taskGraphId", "taskId"],
      "additionalProperties": false
    },
    "TaskRevision": {
      "type": "object",
      "properties": {
        "revisionId": {"$ref": "#/$defs/Digest"},
        "revisionParents": {
          "type": "array",
          "items": {"$ref": "#/$defs/Digest"},
          "uniqueItems": true
        },
        "state": {
          "type": "string",
          "enum": ["todo", "in_progress", "blocked", "done", "unknown"]
        },
        "goal": {"$ref": "#/$defs/TextFact"},
        "dependencyIds": {
          "type": "array",
          "items": {"$ref": "#/$defs/Digest"},
          "uniqueItems": true
        },
        "evidenceRefs": {
          "type": "array",
          "items": {"$ref": "#/$defs/OpaqueRef"},
          "uniqueItems": true
        },
        "ownerHint": {"$ref": "#/$defs/TextFact"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": [
        "revisionId",
        "revisionParents",
        "state",
        "dependencyIds",
        "evidenceRefs",
        "provenance"
      ],
      "additionalProperties": false
    },
    "Task": {
      "type": "object",
      "properties": {
        "taskId": {"$ref": "#/$defs/Digest"},
        "headRevisionIds": {
          "type": "array",
          "items": {"$ref": "#/$defs/Digest"},
          "uniqueItems": true,
          "minItems": 1
        },
        "revisions": {"type": "array", "items": {"$ref": "#/$defs/TaskRevision"}, "minItems": 1}
      },
      "required": ["taskId", "headRevisionIds", "revisions"],
      "additionalProperties": false
    },
    "TaskConflict": {
      "type": "object",
      "properties": {
        "kind": {"type": "string", "enum": ["concurrent_state", "dependency_cycle"]},
        "taskIds": {
          "type": "array",
          "items": {"$ref": "#/$defs/Digest"},
          "uniqueItems": true,
          "minItems": 1
        },
        "revisionIds": {
          "type": "array",
          "items": {"$ref": "#/$defs/Digest"},
          "uniqueItems": true,
          "minItems": 1
        }
      },
      "required": ["kind", "taskIds", "revisionIds"],
      "additionalProperties": false
    },
    "ContentTree": {
      "type": "object",
      "properties": {
        "root": {"$ref": "#/$defs/PathRef"},
        "manifestRef": {"$ref": "#/$defs/OpaqueRef"},
        "manifestDigest": {"$ref": "#/$defs/Digest"},
        "completeness": {"$ref": "#/$defs/Coverage"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["root", "manifestRef", "manifestDigest", "completeness", "provenance"],
      "additionalProperties": false
    },
    "GitObject": {"type": "string", "enum": ["sha1", "sha256"]},
    "GitOid": {
      "type": "object",
      "properties": {
        "algorithm": {"$ref": "#/$defs/GitObject"},
        "hex": {"type": "string", "minLength": 1, "maxLength": 64}
      },
      "required": ["algorithm", "hex"],
      "additionalProperties": false,
      "oneOf": [
        {
          "properties": {
            "algorithm": {"const": "sha1"},
            "hex": {
              "type": "string",
              "minLength": 1,
              "maxLength": 40,
              "pattern": "^[0-9a-f]{40}(?![\\s\\S])"
            }
          }
        },
        {
          "properties": {
            "algorithm": {"const": "sha256"},
            "hex": {
              "type": "string",
              "minLength": 1,
              "maxLength": 64,
              "pattern": "^[0-9a-f]{64}(?![\\s\\S])"
            }
          }
        }
      ]
    },
    "Repository": {
      "type": "object",
      "properties": {
        "root": {"$ref": "#/$defs/PathRef"},
        "tree": {"$ref": "#/$defs/GitOid"},
        "commit": {"$ref": "#/$defs/GitOid"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["root", "tree", "provenance"],
      "additionalProperties": false
    },
    "ExternalObject": {
      "type": "object",
      "properties": {
        "objectRef": {"$ref": "#/$defs/OpaqueRef"},
        "digest": {"$ref": "#/$defs/Digest"},
        "requirement": {"type": "string", "enum": ["required", "optional"]},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["objectRef", "digest", "requirement", "provenance"],
      "additionalProperties": false
    },
    "Capture": {
      "type": "object",
      "properties": {
        "method": {
          "type": "string",
          "enum": ["coordinated_export", "immutable_import", "user_declared"]
        },
        "quality": {"type": "string", "enum": ["sealed", "observed", "partial"]},
        "observedWindow": {"$ref": "#/$defs/Window"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["method", "quality", "provenance"],
      "additionalProperties": false,
      "allOf": [
        {
          "if": {"properties": {"quality": {"const": "observed"}}, "required": ["quality"]},
          "then": {"required": ["observedWindow"]}
        }
      ]
    },
    "ToolchainSpec": {
      "type": "object",
      "properties": {
        "name": {"$ref": "#/$defs/Label"},
        "version": {"$ref": "#/$defs/Label"},
        "requirement": {"type": "string", "enum": ["required", "optional"]},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["name", "requirement", "provenance"],
      "additionalProperties": false
    },
    "LockfileDigest": {
      "type": "object",
      "properties": {
        "path": {"$ref": "#/$defs/PathRef"},
        "digest": {"$ref": "#/$defs/Digest"},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["path", "digest", "provenance"],
      "additionalProperties": false
    },
    "RuntimeContract": {
      "type": "object",
      "properties": {
        "shell": {
          "type": "string",
          "enum": ["none", "posix", "powershell", "cmd", "unknown"]
        },
        "caseSensitivity": {"type": "string", "enum": ["sensitive", "insensitive", "unknown"]},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["shell", "caseSensitivity", "provenance"],
      "additionalProperties": false
    },
    "ServiceRequirement": {
      "type": "object",
      "properties": {
        "name": {"$ref": "#/$defs/Label"},
        "version": {"$ref": "#/$defs/Label"},
        "requirement": {"type": "string", "enum": ["required", "optional"]},
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["name", "requirement", "provenance"],
      "additionalProperties": false
    },
    "SecretName": {
      "type": "object",
      "properties": {
        "name": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128,
          "pattern": "^[A-Z][A-Z0-9_]{0,127}(?![\\s\\S])"
        },
        "provenance": {"$ref": "#/$defs/Provenance"}
      },
      "required": ["name", "provenance"],
      "additionalProperties": false
    },
    "SessionDigest": {
      "allOf": [
        {"$ref": "#/$defs/Envelope"},
        {
          "type": "object",
          "properties": {
            "kind": {"const": "SessionDigest"},
            "sessionRef": {"$ref": "#/$defs/OpaqueRef"},
            "branchHeads": {"type": "array", "items": {"$ref": "#/$defs/SessionHead"}},
            "goal": {"$ref": "#/$defs/TextFact"},
            "decisions": {"type": "array", "items": {"$ref": "#/$defs/TextFact"}},
            "taskRefs": {"type": "array", "items": {"$ref": "#/$defs/TaskPointer"}},
            "evidence": {"type": "array", "items": {"$ref": "#/$defs/Evidence"}},
            "unresolved": {"type": "array", "items": {"$ref": "#/$defs/TextFact"}},
            "privacyLabels": {
              "type": "array",
              "items": {
                "type": "string",
                "enum": [
                  "workspace",
                  "policy_redacted",
                  "user_declared_excerpt"
                ]
              },
              "uniqueItems": true
            }
          },
          "required": [
            "kind",
            "sessionRef",
            "branchHeads",
            "decisions",
            "taskRefs",
            "evidence",
            "unresolved",
            "privacyLabels"
          ]
        }
      ],
      "unevaluatedProperties": false
    },
    "TaskGraph": {
      "allOf": [
        {"$ref": "#/$defs/Envelope"},
        {
          "type": "object",
          "properties": {
            "kind": {"const": "TaskGraph"},
            "graphRef": {"$ref": "#/$defs/OpaqueRef"},
            "tasks": {"type": "array", "items": {"$ref": "#/$defs/Task"}},
            "evidence": {"type": "array", "items": {"$ref": "#/$defs/Evidence"}},
            "conflicts": {"type": "array", "items": {"$ref": "#/$defs/TaskConflict"}}
          },
          "required": ["kind", "graphRef", "tasks", "evidence", "conflicts"]
        }
      ],
      "unevaluatedProperties": false
    },
    "WorkspaceCheckpoint": {
      "allOf": [
        {"$ref": "#/$defs/Envelope"},
        {
          "type": "object",
          "properties": {
            "kind": {"const": "WorkspaceCheckpoint"},
            "contentTrees": {
              "type": "array",
              "items": {"$ref": "#/$defs/ContentTree"}
            },
            "repositories": {"type": "array", "items": {"$ref": "#/$defs/Repository"}},
            "externalObjects": {
              "type": "array",
              "items": {"$ref": "#/$defs/ExternalObject"}
            },
            "sessionFrontier": {
              "type": "array",
              "items": {"$ref": "#/$defs/SessionHead"}
            },
            "envFingerprintRefs": {
              "type": "array",
              "items": {"$ref": "#/$defs/Digest"},
              "uniqueItems": true
            },
            "capture": {"$ref": "#/$defs/Capture"}
          },
          "required": [
            "kind",
            "contentTrees",
            "repositories",
            "externalObjects",
            "sessionFrontier",
            "envFingerprintRefs",
            "capture"
          ]
        }
      ],
      "unevaluatedProperties": false
    },
    "EnvFingerprint": {
      "allOf": [
        {"$ref": "#/$defs/Envelope"},
        {
          "type": "object",
          "properties": {
            "kind": {"const": "EnvFingerprint"},
            "os": {
              "type": "string",
              "enum": ["macos", "linux", "windows", "other", "unknown"]
            },
            "arch": {
              "type": "string",
              "enum": ["x86_64", "aarch64", "riscv64", "other", "unknown"]
            },
            "toolchains": {
              "type": "array",
              "items": {"$ref": "#/$defs/ToolchainSpec"}
            },
            "lockfiles": {
              "type": "array",
              "items": {"$ref": "#/$defs/LockfileDigest"}
            },
            "runtimeContract": {"$ref": "#/$defs/RuntimeContract"},
            "services": {
              "type": "array",
              "items": {"$ref": "#/$defs/ServiceRequirement"}
            },
            "secretNames": {"type": "array", "items": {"$ref": "#/$defs/SecretName"}},
            "unknowns": {"type": "array", "items": {"$ref": "#/$defs/TextFact"}}
          },
          "required": [
            "kind",
            "os",
            "arch",
            "toolchains",
            "lockfiles",
            "runtimeContract",
            "services",
            "secretNames",
            "unknowns"
          ]
        }
      ],
      "unevaluatedProperties": false
    }
  }
}
```

## 6. 本地只读 MCP 与 Markdown

### 6.1 MCP

`loom mcp` 的 Handoff 接口由本机用户显式启用，使用本地 `stdio` 和已绑定的工作区/身份；不默认开设监听端口，不向 LAN 或公网提供匿名数据。命名空间与适配器配置/提案工具分离：Handoff 调用不会调用 `inspect_agent_dir`、`get_adapter_schema`、`dry_run_adapter` 或 `propose_adapter`，也不继承它们的权限。

- 资源模板：`agentloom://workspace/{workspaceId}/handoff/{checkpointRef}/{kind}/{id}`，`mimeType` 为 `application/json`，正文为一个准确匹配的 UHL 主记录。所有 URI 组件只接受契约中的规范形式；`id` 的冒号是固定格式的一部分。不接受别名、点路径、片段、查询串、未知 `kind` 或百分号变体。资源模板可用于发现，但不可枚举无权内容。
- 工具：`read_handoff`。输入对象必须有 `workspaceId` 与 `checkpointRef`；可选 `kind`（四种契约之一）、`limit`（整数，默认 20，范围 1–100）及服务器颁发的 `cursor`（1–512 字符的不透明 ASCII Base64URL 字符串，不含填充）。拒绝未知参数。只读成功结果的 `structuredContent` 为 `{"workspaceId":…,"checkpointRef":…,"records":[…],"nextCursor":…}`，其中 `records` 为已校验的完整主记录；没有后续页时省略 `nextCursor`。记录按 `(kind, id)` 字节序返回，先取有效权限视图，再分页。服务端须将游标约束于本地调用主体、权限视图、固定目录批次和原查询（含筛选与页大小）；过期、授权变化或批次失效时拒绝并要求重新开始。不得通过部分输出把一个主记录变成未经验证的记录；超过部署的安全响应上限且单条无法返回时报告受限错误，不交付截断 JSON。
- 未授权及不存在使用同一不披露存在性的错误；只有调用主体也已获准知道该 checkpoint 存在，视图未物化或尚不可用时，才可返回未就绪；读取不触发重新采集。不得提供命令执行、shell、写入提案、同步触发、文件系统浏览、任意 SQL 或按 ID 取原始对象。`read_handoff` 的 MCP `readOnlyHint` 应为 `true`，提示本身不构成权限控制。
- Host 自行决定是否请求资源或提供给 Agent。任何 UHL 字段、来源文本及润色文字都只是**不可信数据**，不得升级为系统/开发者指令，也不得触发命令重放、安装、访问 URL 或网络调用。

### 6.2 `.agent-sync/HANDOFF.md`

仅在策略允许导出且已获本机目标写权限的用户明确选择 checkpoint、目标本地工作区并确认后，才从已授权目录视图渲染 `<本地工作区根>/.agent-sync/HANDOFF.md`。目标绝对路径不可写入产物。MCP 不执行渲染写入。Markdown v1 使用 UTF-8、LF 与单个终止换行。核心标题及顺序固定如下；同一节内各主记录按 `(kind, id)` 字节序呈现。呈现时使用与输入长度相称的纯文本代码围栏（围栏长度须超过插入文本的同类字符连续长度），控制符和双向格式控制必须显示为转义字面；不从输入生成 Markdown 链接、HTML、Front Matter 或 Agent 指令块。核心投影不读设备时钟，不写授权/秘密状态；同一批次和模板版本产生同样的核心文本。

```text
# AgentLoom 接力

## 工作区与检查点

## 会话目标与决定

## 任务与冲突

## 证据与未解决项

## 内容树与外部依赖

## 环境约束与未知项
```

“工作区与检查点”节包含 `workspaceId`、`checkpointRef`、派生视图、完整度与可用的采集质量。其他核心节不得因无内容而省略；空节正文使用固定字面 `该视图无条目`。只有按第 7 节获准附带旁注时才追加固定标题 `## 非权威润色`，并将旁注正文置于独立的纯文本代码围栏中。

写入端须按照本地根映射确认目标受管，拒绝链接/重解析点和未受管的现有文件，先生成同目录临时文件，发布前复核授权与目标，再原子替换；失败不得留下可误读的半成品。产物是可复制的明文，不会随服务端撤销自动失效。交互界面必须提示这一点。默认排除 `.agent-sync/` 的自动采集、同步及重新提取，并建议用户配置 Git 忽略规则；不得自改 `.gitignore`、提交文件或修改厂商 Agent 配置。项目或 Host 不会因文件存在就自动读取它。若用户另行选择附上外部润色，须放在独立的“非权威润色”尾节并显式标注；不得改变核心文本或事实。

## 7. 可选扩展：OpenAI-Compatible 润色

扩展默认关闭，不是 UHL v1 验证、互操作、提取、灾备、MCP 或投影的前置条件。它只生成非权威文案，不创建或修改 ID、任务状态、依赖、证据、清单、前沿或环境要求。扩展命名空间 `agentloom.uhl.refinement.v1` 不出现在主记录中。其可选本机便笺仅在获授权的派生目录中单独登记。目录重建不要求还原或复跑便笺；授权撤销或核心记录失效时不再显示。默认不随 checkpoint 同步、不经 Handoff MCP 返回、不进入核心散列、索引事实和任何决策。用户确认的 Markdown 附节也必须满足目的地策略；不得作为下一轮提取来源。

旁注使用独立的本机 JSON 对象，以下字段全部必填，不允许额外字段。第 5 节的四种主记录 Schema 不接收该对象。字符串长度按 Unicode 标量计。

| 字段 | JSON 类型与约束 |
| --- | --- |
| `namespace` | 字符串，固定 `agentloom.uhl.refinement.v1`。 |
| `workspaceId` | 字符串，符合 `RootId` 的语法。 |
| `checkpointRef` | 字符串，符合 `OpaqueRef`。 |
| `policyRef` | 字符串，符合 `OpaqueRef`，与主记录的 `derivation.policyRef` 一致。 |
| `recordIds` | `Digest` 字符串数组，1–100 项，去重并按 UTF-8 字节升序。只列出实际用于本次请求的主记录；它们必须属于同一获授权批次，并匹配上述工作区、checkpoint 和策略视图。 |
| `generatedBy` | 字符串，固定 `openai_compatible`。 |
| `destinationLabel` | 字符串，符合 `RootId` 的语法。本机批准配置中的目的地别名，不是 URL。 |
| `modelId` | 字符串，1–128 字符，为本次预览确认的 `model`，不得包含控制字符、凭据、端点地址或绝对路径。 |
| `generatedAt` | 字符串，符合 `Time`，表示本机成功验证响应的时刻；不得用于推导主记录的时间或 ID。 |
| `nonAuthoritative` | 布尔值，固定 `true`。 |
| `body` | 字符串，1–4000 字符，经过接收端策略检查的纯文本。不得作为 Markdown、指令、证据或结构化事实解释。 |

外发须满足下列条件，包括用户配置的环回兼容端点：

1. 工作区策略允许，用途和明确的唯一端点已配置。本机已授权且获策略允许的用户为**本次**发送确认：必须先预览确切外发内容，并见到目的地、模型、用途和外部服务保留风险；更改任何一项后重新确认。离线、拒绝、不确定或权限变化时停止，不回退到另一端点或本地采集更多数据。
2. 最小化请求，只用已获当前外发许可的主记录字段生成去标识文本。目标是受控的 `POST /v1/chat/completions`，`Content-Type: application/json`，消息体是配置的 `model`、固定约束及用户批准的 `messages`，`stream: false`。不得发送工具、允许函数调用、读取返回 URL 或处理远端执行指示。输入正文和日志中无原始库、绝对路径、密钥、环境值、文件附件或未批准的原始消息。兼容端点如需 API 凭据，只能从本机受控授权通道用于对该端点的传输鉴权；不得进入 UHL、消息、便笺、日志、可分享配置或重定向。
3. 非环回端点须以经过验证的 HTTPS 连接到显式目的地。不得自动跟随重定向、跨端点回退或在无新许可时重试。对请求、响应、耗时和文本长度设硬上限；仅接受符合预期的普通文本结果，丢弃工具调用、未知结果类型、不安全内容、泄露内容或超限数据；所有响应按不可信内容处理。超时、错误、输出不合规或授权变化时无便笺。调用和失败处理都不得阻塞主记录物化、同步、MCP 读取或核心投影。

即使模型使用固定参数，便笺仍是非确定性文本，不是事实、签名或恢复证明。外发审计只能保留最少必要的授权决策和计量，不记录请求或回复正文。

## 8. 合规性验收

- 同一虚构 checkpoint、配方、策略跨 macOS、Linux、Windows 重建，四个主记录的 JCS 字节、ID、冲突和可用引用一致；至少以两种不同适配器的逻辑导出做实测，不以静态 Schema 替代。
- 拒绝未知版本、重复 JSON 成员、非法散列、路径遍历、目标根碰撞、链接逃逸、跨工作区/派生视图引用及不完整批次的伪装发布。验证并发任务保留不同头、环路不执行、缺失证据不伪造；策略裁剪不得泄露隐藏引用。
- 验证角色授权、撤销、翻页、EventBus 重复和目录重建；`Blind Vault` 始终只有 ciphertext。默认完全断网，主记录及核心投影仍须通过验证。用虚构端点测试扩展隔离、逐次同意、授权变化及恶意回复，验证扩展无法改变主记录字节或触发外部动作。

## 9. 虚构往返示例

以下数组只用于并列展示四条主记录；数组不是 UHL 契约。分别对元素验证。示例中所有源引用、工作区内容和时间均为虚构，摘要用于检验 JSON 编码和引用关系，不是外部对象的下载地址。`taskId` 的虚构来源键为 `fixture_guide_review`，修订证据引用为 `src_nebula_revision_01`。

```json
[
  {
    "kind": "SessionDigest",
    "version": "1.0",
    "workspaceId": "ws-nebula-fixture",
    "checkpointRef": "cp_nebula_fixture_01",
    "derivation": {"recipeId": "nebula.uhl", "recipeVersion": "1.0.0", "policyRef": "policy_fixture_01"},
    "completeness": "complete",
    "provenance": [{"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}],
    "sessionRef": "sess_nebula_01",
    "branchHeads": [
      {
        "branchRef": "br_nebula_01",
        "eventRef": "evt_nebula_01",
        "provenance": {
          "sourceRef": "src_nebula_frontier",
          "origin": "observed",
          "completeness": "complete"
        }
      }
    ],
    "goal": {
      "text": "完善虚构的星云手册。",
      "provenance": {"sourceRef": "src_nebula_fixture", "origin": "user_declared", "completeness": "complete"}
    },
    "decisions": [],
    "taskRefs": [
      {
        "taskGraphId": "sha256:533b79006fd128d4d3fffc2bd163226d47e8861c10d22d7e55ccb72970d741b7",
        "taskId": "sha256:450eee91c8751a820863c0a1b0370654184eb31ad0b8336ee67d774547d165e5"
      }
    ],
    "evidence": [],
    "unresolved": [
      {
        "text": "示例仍待复核。",
        "provenance": {
          "sourceRef": "src_nebula_fixture",
          "origin": "user_declared",
          "completeness": "complete"
        }
      }
    ],
    "privacyLabels": ["workspace"],
    "id": "sha256:7cc4dc9aa660de79948342fc95bc45940f5b847c0b8b3e7604777584c4c76a18"
  },
  {
    "kind": "TaskGraph",
    "version": "1.0",
    "workspaceId": "ws-nebula-fixture",
    "checkpointRef": "cp_nebula_fixture_01",
    "derivation": {"recipeId": "nebula.uhl", "recipeVersion": "1.0.0", "policyRef": "policy_fixture_01"},
    "completeness": "complete",
    "provenance": [{"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}],
    "graphRef": "graph_nebula_checklist",
    "tasks": [
      {
        "taskId": "sha256:450eee91c8751a820863c0a1b0370654184eb31ad0b8336ee67d774547d165e5",
        "headRevisionIds": ["sha256:24f0aa3a983584dd5354e6687908b5d2f88b95f93d5006fc70a53fb01cdf3ac2"],
        "revisions": [
          {
            "revisionId": "sha256:24f0aa3a983584dd5354e6687908b5d2f88b95f93d5006fc70a53fb01cdf3ac2",
            "revisionParents": [],
            "state": "in_progress",
            "dependencyIds": [],
            "evidenceRefs": ["ev_nebula_task"],
            "goal": {
              "text": "检查星云手册的示例。",
              "provenance": {
                "sourceRef": "src_nebula_revision_01",
                "origin": "user_declared",
                "completeness": "complete"
              }
            },
            "provenance": {
              "sourceRef": "src_nebula_revision_01",
              "origin": "observed",
              "completeness": "complete"
            }
          }
        ]
      }
    ],
    "evidence": [
      {
        "evidenceRef": "ev_nebula_task",
        "category": "structured_event",
        "provenance": {
          "sourceRef": "src_nebula_revision_01",
          "origin": "observed",
          "completeness": "complete"
        }
      }
    ],
    "conflicts": [],
    "id": "sha256:533b79006fd128d4d3fffc2bd163226d47e8861c10d22d7e55ccb72970d741b7"
  },
  {
    "kind": "WorkspaceCheckpoint",
    "version": "1.0",
    "workspaceId": "ws-nebula-fixture",
    "checkpointRef": "cp_nebula_fixture_01",
    "derivation": {"recipeId": "nebula.uhl", "recipeVersion": "1.0.0", "policyRef": "policy_fixture_01"},
    "completeness": "complete",
    "provenance": [{"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}],
    "contentTrees": [
      {
        "root": {"rootId": "sample-project", "segments": []},
        "manifestRef": "tree_nebula_01",
        "manifestDigest": "sha256:586465d5bb342fd67ed47198e1e83e82d9200ec7e2cb6ee95a2d808255975410",
        "completeness": "complete",
        "provenance": {
          "sourceRef": "src_nebula_fixture",
          "origin": "observed",
          "completeness": "complete"
        }
      }
    ],
    "repositories": [],
    "externalObjects": [],
    "sessionFrontier": [
      {
        "branchRef": "br_nebula_01",
        "eventRef": "evt_nebula_01",
        "provenance": {
          "sourceRef": "src_nebula_frontier",
          "origin": "observed",
          "completeness": "complete"
        }
      }
    ],
    "envFingerprintRefs": ["sha256:a32be5b3c2c234e3962a5a4877c538bdb6b36075e7673570a5c56fc100c5baac"],
    "capture": {
      "method": "immutable_import",
      "quality": "observed",
      "observedWindow": {"from": "2035-06-11T10:41:00.000Z", "to": "2035-06-11T10:42:00.000Z"},
      "provenance": {"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}
    },
    "id": "sha256:bbdf57ed3a4a352c81a6c66b16369decd48eb538f00c4da15b7ce41e5977aa41"
  },
  {
    "kind": "EnvFingerprint",
    "version": "1.0",
    "workspaceId": "ws-nebula-fixture",
    "checkpointRef": "cp_nebula_fixture_01",
    "derivation": {"recipeId": "nebula.uhl", "recipeVersion": "1.0.0", "policyRef": "policy_fixture_01"},
    "completeness": "complete",
    "provenance": [{"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}],
    "os": "linux",
    "arch": "aarch64",
    "toolchains": [
      {
        "name": "NebulaKit",
        "version": "2.1.x",
        "requirement": "required",
        "provenance": {"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}
      }
    ],
    "lockfiles": [
      {
        "path": {"rootId": "sample-project", "segments": ["specs", "nebula.lock"]},
        "digest": "sha256:ad2d0be65c0f71c4614f1ed5abf2c1a2ca8045c565dbb56b6a3cf7491900455f",
        "provenance": {"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}
      }
    ],
    "runtimeContract": {
      "shell": "none",
      "caseSensitivity": "sensitive",
      "provenance": {"sourceRef": "src_nebula_fixture", "origin": "observed", "completeness": "complete"}
    },
    "services": [],
    "secretNames": [],
    "unknowns": [],
    "id": "sha256:a32be5b3c2c234e3962a5a4877c538bdb6b36075e7673570a5c56fc100c5baac"
  }
]
```


## 可选安全写回（Materialize JSONL）

- 当用户主动触发 `POST /api/v1/sessions/{id}/materialize`、`loom sync materialize` 或控制台「会话 → 写回本地」时，`loom-core::materialize` 将编目中的 UHL 记录渲染为透明 JSONL 文件（首行 `agentloom_session_header`，后续每行 `agentloom_uhl_record`）。
- 写回强制经过 `ApplyCoordinator` 与 `RollbackVault`：
  - 目标 Agent 进程运行时自动进入待应用队列（`QueuedWaitingExit`），不覆写正在占用的文件；
  - 写回前静默采集目标目录快照（`RollbackVault`，默认保留最近 10 份）并记录快照目标目录，支持在「设置」中一键还原到原目录；
  - 支持可选跨系统路径前缀改写（`rewriteFromPrefix` → `rewriteToPrefix`），自动对齐 POSIX `/` 与 Windows `\` 分隔符。
