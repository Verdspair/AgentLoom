import { isMap, parseDocument } from "yaml";
import type { AdapterIssue, OrthogonalBlockId } from "../types/loom";

export interface AdapterFormModel {
  id: string;
  rootId: string;
  rootRole: "agentData" | "workspace" | "globalAssets";
  sourceId: string;
  sourceKind: "textLog" | "sqliteSlice" | "workspaceAssets";
  textEncoding: "jsonl" | "utf8-lines";
  globPattern: string;
  sessionIdPointer: string;
  textPointer: string;
  rolePointer: string;
  timestampPointer: string;
  sqlitePathSegments: string;
  sqliteTableName: string;
  sqliteKeyColumn: string;
  sqliteSessionColumn: string;
  sqliteTextColumn: string;
  workspaceIncludeGlob: string;
  workspaceExcludeGlob: string;
  gitWip: boolean;
  maxRecordBytes: number;
  maxScanFiles: number;
  rollbackSnapshots: number;
  graphEnabled: boolean;
  handoffEnabled: boolean;
}

const SLUG_RE = /^[a-z][a-z0-9-]{0,63}$/;
const POINTER_RE = /^(?:\/(?:[^/~\u0000-\u001F\u007F-\u009F]|~[01])*)+$/;
const SQL_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;
const SEGMENT_RE = /^(?!\.{1,2}$)[^/\\:\u0000-\u001F\u007F-\u009F]+$/;
const REDLINE_SECRET_RE = /(auth|cookie|credential|oauth|token|secret|keychain|password|private[_-]?key|session[_-]?cookie)/i;

export function defaultAdapterFormModel(): AdapterFormModel {
  return {
    id: "demo-cli",
    rootId: "agentdata",
    rootRole: "agentData",
    sourceId: "session-log",
    sourceKind: "textLog",
    textEncoding: "jsonl",
    globPattern: "sessions/*.jsonl",
    sessionIdPointer: "/session_id",
    textPointer: "/message/text",
    rolePointer: "/role",
    timestampPointer: "/observed_at",
    sqlitePathSegments: "storage/demo-chat.sqlite",
    sqliteTableName: "chat_event",
    sqliteKeyColumn: "event_id",
    sqliteSessionColumn: "thread_id",
    sqliteTextColumn: "body_text",
    workspaceIncludeGlob: "skills/**/*.md",
    workspaceExcludeGlob: "node_modules/**",
    gitWip: false,
    maxRecordBytes: 65536,
    maxScanFiles: 10000,
    rollbackSnapshots: 10,
    graphEnabled: true,
    handoffEnabled: true
  };
}

function splitSegments(raw: string): string[] {
  return raw
    .split("/")
    .map((part) => part.trim())
    .filter((part) => part.length > 0);
}

function asString(value: unknown, fallback: string): string {
  return typeof value === "string" && value.length > 0 ? value : fallback;
}

function asNumber(value: unknown, fallback: number): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function asBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function asStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) {
    return [];
  }
  return value.filter((item): item is string => typeof item === "string");
}

export type BridgeLocale = "zh-CN" | "en";

export function extractFormFromYaml(
  yamlText: string,
  locale: BridgeLocale = "zh-CN"
): {
  model: AdapterFormModel;
  parseError: string | null;
} {
  const fallback = defaultAdapterFormModel();
  const doc = parseDocument(yamlText, { uniqueKeys: true });
  if (doc.errors.length > 0) {
    return {
      model: fallback,
      parseError: doc.errors[0]?.message ?? (locale === "en" ? "YAML syntax error" : "YAML 语法解析失败")
    };
  }
  const raw = doc.toJSON();
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return {
      model: fallback,
      parseError: locale === "en" ? "Top-level document must be a YAML object" : "顶层文档必须是 YAML 对象"
    };
  }
  const obj = raw as Record<string, unknown>;
  const roots =
    obj.roots && typeof obj.roots === "object" && !Array.isArray(obj.roots)
      ? (obj.roots as Record<string, unknown>)
      : {};
  const rootEntries = Object.entries(roots);
  const firstRootId = rootEntries[0]?.[0] ?? fallback.rootId;
  const firstRootRoleRaw = rootEntries[0]?.[1];
  const rootRole: AdapterFormModel["rootRole"] =
    firstRootRoleRaw === "workspace" || firstRootRoleRaw === "globalAssets"
      ? firstRootRoleRaw
      : "agentData";

  const sources =
    obj.sources && typeof obj.sources === "object" && !Array.isArray(obj.sources)
      ? (obj.sources as Record<string, unknown>)
      : {};
  const sourceEntries = Object.entries(sources);
  const firstSourceId = sourceEntries[0]?.[0] ?? fallback.sourceId;
  const firstSource =
    sourceEntries[0]?.[1] &&
    typeof sourceEntries[0]?.[1] === "object" &&
    !Array.isArray(sourceEntries[0]?.[1])
      ? (sourceEntries[0][1] as Record<string, unknown>)
      : {};

  const sourceKindRaw = firstSource.kind;
  const sourceKind: AdapterFormModel["sourceKind"] =
    sourceKindRaw === "sqliteSlice" || sourceKindRaw === "workspaceAssets"
      ? sourceKindRaw
      : "textLog";

  const fields =
    firstSource.fields &&
    typeof firstSource.fields === "object" &&
    !Array.isArray(firstSource.fields)
      ? (firstSource.fields as Record<string, unknown>)
      : {};

  const firstTableList = Array.isArray(firstSource.tables) ? firstSource.tables : [];
  const firstTable =
    firstTableList[0] && typeof firstTableList[0] === "object"
      ? (firstTableList[0] as Record<string, unknown>)
      : {};
  const tableColumns =
    firstTable.columns && typeof firstTable.columns === "object"
      ? (firstTable.columns as Record<string, unknown>)
      : {};
  const tableKeys = asStringArray(firstTable.key);

  const sqlitePath =
    firstSource.path && typeof firstSource.path === "object"
      ? asStringArray((firstSource.path as Record<string, unknown>).segments)
      : [];

  const includeGlobs = Array.isArray(firstSource.include) ? firstSource.include : [];
  const excludeGlobs = Array.isArray(firstSource.exclude) ? firstSource.exclude : [];
  const firstInclude = Array.isArray(includeGlobs[0])
    ? asStringArray(includeGlobs[0]).join("/")
    : fallback.workspaceIncludeGlob;
  const firstExclude = Array.isArray(excludeGlobs[0])
    ? asStringArray(excludeGlobs[0]).join("/")
    : fallback.workspaceExcludeGlob;

  const options =
    obj.options && typeof obj.options === "object" && !Array.isArray(obj.options)
      ? (obj.options as Record<string, unknown>)
      : {};
  const capture =
    options.capture && typeof options.capture === "object" && !Array.isArray(options.capture)
      ? (options.capture as Record<string, unknown>)
      : {};
  const retain =
    options.retain && typeof options.retain === "object" && !Array.isArray(options.retain)
      ? (options.retain as Record<string, unknown>)
      : {};

  const globSegments = asStringArray(firstSource.glob);

  return {
    parseError: null,
    model: {
      id: asString(obj.id, fallback.id),
      rootId: firstRootId,
      rootRole,
      sourceId: firstSourceId,
      sourceKind,
      textEncoding: firstSource.encoding === "utf8-lines" ? "utf8-lines" : "jsonl",
      globPattern: globSegments.length > 0 ? globSegments.join("/") : fallback.globPattern,
      sessionIdPointer: asString(fields.sessionId, fallback.sessionIdPointer),
      textPointer: asString(fields.text, fallback.textPointer),
      rolePointer: asString(fields.role, fallback.rolePointer),
      timestampPointer: asString(fields.timestamp, fallback.timestampPointer),
      sqlitePathSegments:
        sqlitePath.length > 0 ? sqlitePath.join("/") : fallback.sqlitePathSegments,
      sqliteTableName: asString(firstTable.name, fallback.sqliteTableName),
      sqliteKeyColumn: tableKeys[0] ?? fallback.sqliteKeyColumn,
      sqliteSessionColumn: asString(tableColumns.sessionId, fallback.sqliteSessionColumn),
      sqliteTextColumn: asString(tableColumns.text, fallback.sqliteTextColumn),
      workspaceIncludeGlob: firstInclude,
      workspaceExcludeGlob: firstExclude,
      gitWip: asBoolean(firstSource.gitWip, fallback.gitWip),
      maxRecordBytes: asNumber(capture.maxRecordBytes, fallback.maxRecordBytes),
      maxScanFiles: asNumber(capture.maxScanFiles, fallback.maxScanFiles),
      rollbackSnapshots: asNumber(retain.rollbackSnapshots, fallback.rollbackSnapshots),
      graphEnabled: asBoolean(options.graphEnabled, fallback.graphEnabled),
      handoffEnabled: asBoolean(options.handoffEnabled, fallback.handoffEnabled)
    }
  };
}

export function patchYamlWithForm(existingYaml: string, form: AdapterFormModel): string {
  const doc = parseDocument(existingYaml, { uniqueKeys: true });
  if (doc.errors.length > 0 || !isMap(doc.contents)) {
    const fresh = parseDocument(
      [
        "version: 1",
        "kind: Adapter",
        `id: ${form.id}`,
        "roots: {}",
        "sources: {}",
        "options: {}"
      ].join("\n")
    );
    return applyFormMutations(fresh, form);
  }
  return applyFormMutations(doc, form);
}

function applyFormMutations(doc: ReturnType<typeof parseDocument>, form: AdapterFormModel): string {
  doc.setIn(["version"], 1);
  doc.setIn(["kind"], "Adapter");
  doc.setIn(["id"], form.id);

  const rootRole =
    form.sourceKind === "workspaceAssets" && form.rootRole === "agentData"
      ? "workspace"
      : form.sourceKind !== "workspaceAssets"
        ? "agentData"
        : form.rootRole;

  const existingRoots = doc.getIn(["roots"]);
  if (isMap(existingRoots)) {
    const firstKey = existingRoots.items[0]?.key;
    const firstKeyStr = firstKey ? String(firstKey) : null;
    if (firstKeyStr && firstKeyStr !== form.rootId) {
      doc.deleteIn(["roots", firstKeyStr]);
    }
  }
  doc.setIn(["roots", form.rootId], rootRole);

  const existingSources = doc.getIn(["sources"]);
  if (isMap(existingSources)) {
    const firstKey = existingSources.items[0]?.key;
    const firstKeyStr = firstKey ? String(firstKey) : null;
    if (firstKeyStr && firstKeyStr !== form.sourceId) {
      doc.deleteIn(["sources", firstKeyStr]);
    }
  }

  if (form.sourceKind === "textLog") {
    const payload: Record<string, unknown> = {
      kind: "textLog",
      encoding: form.textEncoding,
      rootId: form.rootId,
      glob: splitSegments(form.globPattern)
    };
    if (form.textEncoding === "jsonl") {
      payload.fields = {
        sessionId: form.sessionIdPointer,
        role: form.rolePointer,
        text: form.textPointer,
        timestamp: form.timestampPointer
      };
    }
    doc.setIn(["sources", form.sourceId], payload);
  } else if (form.sourceKind === "sqliteSlice") {
    doc.setIn(["sources", form.sourceId], {
      kind: "sqliteSlice",
      path: {
        rootId: form.rootId,
        segments: splitSegments(form.sqlitePathSegments)
      },
      tables: [
        {
          name: form.sqliteTableName,
          key: [form.sqliteKeyColumn],
          columns: {
            id: form.sqliteKeyColumn,
            sessionId: form.sqliteSessionColumn,
            text: form.sqliteTextColumn
          }
        }
      ]
    });
  } else {
    const excludeSegments = splitSegments(form.workspaceExcludeGlob);
    const payload: Record<string, unknown> = {
      kind: "workspaceAssets",
      base: {
        rootId: form.rootId,
        segments: []
      },
      include: [splitSegments(form.workspaceIncludeGlob)],
      gitWip: form.gitWip
    };
    if (excludeSegments.length > 0) {
      payload.exclude = [excludeSegments];
    }
    doc.setIn(["sources", form.sourceId], payload);
  }

  doc.setIn(["options", "capture", "maxRecordBytes"], form.maxRecordBytes);
  doc.setIn(["options", "capture", "maxScanFiles"], form.maxScanFiles);
  doc.setIn(["options", "retain", "rollbackSnapshots"], form.rollbackSnapshots);
  doc.setIn(["options", "graphEnabled"], form.graphEnabled);
  doc.setIn(["options", "handoffEnabled"], form.handoffEnabled);

  return doc.toString({ indent: 2, lineWidth: 100 });
}

export function deriveBlocksFromYaml(yamlText: string): OrthogonalBlockId[] {
  const doc = parseDocument(yamlText, { uniqueKeys: true });
  if (doc.errors.length > 0) {
    return [];
  }
  const raw = doc.toJSON();
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return [];
  }
  const obj = raw as Record<string, unknown>;
  const blocks = new Set<OrthogonalBlockId>();
  const sources =
    obj.sources && typeof obj.sources === "object" && !Array.isArray(obj.sources)
      ? (obj.sources as Record<string, unknown>)
      : {};
  for (const sourceVal of Object.values(sources)) {
    if (!sourceVal || typeof sourceVal !== "object") {
      continue;
    }
    const kind = (sourceVal as Record<string, unknown>).kind;
    if (kind === "textLog") {
      blocks.add("TextLogBlock");
    } else if (kind === "sqliteSlice") {
      blocks.add("SqliteSliceBlock");
    } else if (kind === "workspaceAssets") {
      blocks.add("WorkspaceAssetBlock");
    }
  }
  const options =
    obj.options && typeof obj.options === "object" && !Array.isArray(obj.options)
      ? (obj.options as Record<string, unknown>)
      : {};
  if (options.graphEnabled !== false) {
    blocks.add("AgentGraphBlock");
  }
  if (options.handoffEnabled !== false) {
    blocks.add("UhlHandoffBlock");
  }
  return Array.from(blocks);
}

export function validateAdapterYamlLocal(
  yamlText: string,
  locale: BridgeLocale = "zh-CN"
): {
  valid: boolean;
  adapterId: string | null;
  issues: AdapterIssue[];
} {
  const issues: AdapterIssue[] = [];
  if (yamlText.trim().length === 0) {
    return {
      valid: false,
      adapterId: null,
      issues: [{ code: "BAD_INPUT", severity: "error", message: locale === "en" ? "Adapter YAML cannot be empty" : "配置内容不能为空" }]
    };
  }

  const doc = parseDocument(yamlText, { uniqueKeys: true });
  if (doc.errors.length > 0) {
    for (const err of doc.errors) {
      issues.push({
        code: "UNSUPPORTED_FORMAT",
        severity: "error",
        message: locale === "en" ? `YAML parse error: ${err.message}` : `YAML 解析失败：${err.message}`
      });
    }
    return { valid: false, adapterId: null, issues };
  }

  const raw = doc.toJSON();
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return {
      valid: false,
      adapterId: null,
      issues: [{ code: "SCHEMA", severity: "error", message: locale === "en" ? "Top-level document must be a YAML mapping" : "顶层节点必须为映射对象" }]
    };
  }

  const obj = raw as Record<string, unknown>;
  const allowedTopKeys = new Set(["version", "kind", "id", "roots", "sources", "options"]);
  for (const key of Object.keys(obj)) {
    if (!allowedTopKeys.has(key)) {
      issues.push({
        code: "SCHEMA",
        severity: "error",
        pointer: `/${key}`,
        message: locale === "en" ? `Unknown top-level field "${key}"` : `未知顶层字段「${key}」`
      });
    }
  }

  if (obj.version !== 1) {
    issues.push({
      code: "UNSUPPORTED_VERSION",
      severity: "error",
      pointer: "/version",
      message: locale === "en" ? "version must be integer 1" : "version 必须固定为整数 1"
    });
  }

  if (obj.kind !== "Adapter") {
    issues.push({
      code: "SCHEMA",
      severity: "error",
      pointer: "/kind",
      message: locale === "en" ? 'kind must be "Adapter"' : 'kind 必须为 "Adapter"'
    });
  }

  const adapterId = typeof obj.id === "string" ? obj.id : null;
  if (!adapterId || !SLUG_RE.test(adapterId)) {
    issues.push({
      code: "SCHEMA",
      severity: "error",
      pointer: "/id",
      message: locale === "en" ? "id must be a lowercase slug (letters, digits, hyphens)" : "名称标识必须以小写字母开头，仅含小写字母、数字和连字符"
    });
  }

  const roots =
    obj.roots && typeof obj.roots === "object" && !Array.isArray(obj.roots)
      ? (obj.roots as Record<string, unknown>)
      : null;
  const declaredRoots = new Map<string, string>();
  if (!roots || Object.keys(roots).length === 0) {
    issues.push({
      code: "SCHEMA",
      severity: "error",
      pointer: "/roots",
      message: locale === "en" ? "roots must declare at least one logical root" : "roots 至少需要声明一个根目录"
    });
  } else {
    for (const [rootId, role] of Object.entries(roots)) {
      if (!SLUG_RE.test(rootId)) {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: `/roots/${rootId}`,
          message: locale === "en" ? `Logical root ID "${rootId}" is not a valid slug` : `根目录标识「${rootId}」不符合命名规范`
        });
      }
      if (role !== "agentData" && role !== "workspace" && role !== "globalAssets") {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: `/roots/${rootId}`,
          message: locale === "en" ? "Root purpose must be agentData, workspace, or globalAssets" : "根目录用途仅支持 agentData / workspace / globalAssets"
        });
      } else {
        declaredRoots.set(rootId, role);
      }
    }
  }

  const sources =
    obj.sources && typeof obj.sources === "object" && !Array.isArray(obj.sources)
      ? (obj.sources as Record<string, unknown>)
      : null;
  if (!sources || Object.keys(sources).length === 0) {
    issues.push({
      code: "SCHEMA",
      severity: "error",
      pointer: "/sources",
      message: locale === "en" ? "sources must declare at least one source" : "sources 至少需要声明一个数据来源"
    });
  } else {
    for (const [sourceId, sourceRaw] of Object.entries(sources)) {
      if (!SLUG_RE.test(sourceId)) {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: `/sources/${sourceId}`,
          sourceId,
          message: locale === "en" ? `Source alias "${sourceId}" is not a valid slug` : `来源别名「${sourceId}」不符合命名规范`
        });
      }
      if (!sourceRaw || typeof sourceRaw !== "object" || Array.isArray(sourceRaw)) {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: `/sources/${sourceId}`,
          sourceId,
          message: locale === "en" ? "source entry must be a mapping object" : "来源配置必须为映射对象"
        });
        continue;
      }
      const src = sourceRaw as Record<string, unknown>;
      if (src.kind === "textLog") {
        const rootId = typeof src.rootId === "string" ? src.rootId : "";
        if (declaredRoots.get(rootId) !== "agentData") {
          issues.push({
            code: "SCOPE",
            severity: "error",
            pointer: `/sources/${sourceId}/rootId`,
            sourceId,
            message: locale === "en" ? "textLog must bind a declared agentData root" : "textLog 必须绑定用途为 agentData 的根目录"
          });
        }
        const glob = asStringArray(src.glob);
        if (glob.length === 0) {
          issues.push({
            code: "SCHEMA",
            severity: "error",
            pointer: `/sources/${sourceId}/glob`,
            sourceId,
            message: locale === "en" ? "textLog must provide non-empty glob segments" : "textLog 必须提供非空匹配路径"
          });
        }
        for (const seg of glob) {
          if (!SEGMENT_RE.test(seg)) {
            issues.push({
              code: "PATH",
              severity: "error",
              pointer: `/sources/${sourceId}/glob`,
              sourceId,
              message: locale === "en" ? "glob contains invalid path segments (no .., slashes, or colons)" : "匹配路径包含非法片段（禁止 ..、斜线或冒号）"
            });
          }
          if (REDLINE_SECRET_RE.test(seg)) {
            issues.push({
              code: "SENSITIVE",
              severity: "error",
              pointer: `/sources/${sourceId}/glob`,
              sourceId,
              message: locale === "en" ? "Blocked by safety rule: login state, cookies, or credential files are forbidden" : "触发安全拦截：禁止匹配登录态、Cookie 或凭据文件"
            });
          }
        }
        if (src.encoding === "jsonl") {
          const fields =
            src.fields && typeof src.fields === "object" && !Array.isArray(src.fields)
              ? (src.fields as Record<string, unknown>)
              : null;
          if (!fields || typeof fields.sessionId !== "string" || typeof fields.text !== "string") {
            issues.push({
              code: "SCHEMA",
              severity: "error",
              pointer: `/sources/${sourceId}/fields`,
              sourceId,
              message: locale === "en" ? "jsonl encoding requires JSON Pointer mappings for sessionId and text" : "jsonl 格式必须配置 sessionId 与 text 字段路径"
            });
          } else {
            for (const [fieldKey, ptr] of Object.entries(fields)) {
              if (typeof ptr !== "string" || !POINTER_RE.test(ptr)) {
                issues.push({
                  code: "SCHEMA",
                  severity: "error",
                  pointer: `/sources/${sourceId}/fields/${fieldKey}`,
                  sourceId,
                  message: locale === "en" ? `Field ${fieldKey} must be a valid JSON Pointer starting with /` : `字段 ${fieldKey} 必须是以 / 开头的合法路径`
                });
              } else if (REDLINE_SECRET_RE.test(ptr)) {
                issues.push({
                  code: "SENSITIVE",
                  severity: "error",
                  pointer: `/sources/${sourceId}/fields/${fieldKey}`,
                  sourceId,
                  message: locale === "en" ? "Blocked by safety rule: credential or auth fields cannot be collected" : "触发安全拦截：禁止采集凭据或登录态字段"
                });
              }
            }
          }
        } else if (src.encoding !== "utf8-lines") {
          issues.push({
            code: "SCHEMA",
            severity: "error",
            pointer: `/sources/${sourceId}/encoding`,
            sourceId,
            message: locale === "en" ? "textLog.encoding must be jsonl or utf8-lines" : "textLog.encoding 仅支持 jsonl 或 utf8-lines"
          });
        }
      } else if (src.kind === "sqliteSlice") {
        const pathObj =
          src.path && typeof src.path === "object" && !Array.isArray(src.path)
            ? (src.path as Record<string, unknown>)
            : null;
        const rootId = pathObj && typeof pathObj.rootId === "string" ? pathObj.rootId : "";
        if (declaredRoots.get(rootId) !== "agentData") {
          issues.push({
            code: "SCOPE",
            severity: "error",
            pointer: `/sources/${sourceId}/path/rootId`,
            sourceId,
            message: locale === "en" ? "sqliteSlice must bind a declared agentData root" : "sqliteSlice 必须绑定用途为 agentData 的根目录"
          });
        }
        const segs = pathObj ? asStringArray(pathObj.segments) : [];
        if (segs.length === 0) {
          issues.push({
            code: "PATH",
            severity: "error",
            pointer: `/sources/${sourceId}/path/segments`,
            sourceId,
            message: locale === "en" ? "sqliteSlice.path.segments must point to an exact file" : "sqliteSlice.path.segments 必须指向具体文件"
          });
        }
        for (const seg of segs) {
          if (!SEGMENT_RE.test(seg) || seg.endsWith("-wal") || seg.endsWith("-shm")) {
            issues.push({
              code: "DENIED",
              severity: "error",
              pointer: `/sources/${sourceId}/path/segments`,
              sourceId,
              message: locale === "en" ? "Invalid path segment or direct live -wal/-shm access is forbidden" : "禁止非法路径或直接读取活跃的 -wal/-shm 文件"
            });
          }
        }
        const tables = Array.isArray(src.tables) ? src.tables : [];
        if (tables.length === 0) {
          issues.push({
            code: "SCHEMA",
            severity: "error",
            pointer: `/sources/${sourceId}/tables`,
            sourceId,
            message: locale === "en" ? "sqliteSlice must declare at least one allowlisted table" : "sqliteSlice 至少需要声明一个数据表"
          });
        }
        for (const tblRaw of tables) {
          if (!tblRaw || typeof tblRaw !== "object") {
            continue;
          }
          const tbl = tblRaw as Record<string, unknown>;
          const name = typeof tbl.name === "string" ? tbl.name : "";
          if (!SQL_NAME_RE.test(name)) {
            issues.push({
              code: "SCHEMA",
              severity: "error",
              pointer: `/sources/${sourceId}/tables`,
              sourceId,
              message: locale === "en" ? "Invalid SQLite table name" : "SQLite 表名不合法"
            });
          } else if (REDLINE_SECRET_RE.test(name)) {
            issues.push({
              code: "SENSITIVE",
              severity: "error",
              pointer: `/sources/${sourceId}/tables`,
              sourceId,
              message: locale === "en" ? "Blocked by safety rule: credential or auth tables are forbidden" : "触发安全拦截：禁止读取疑似凭据或登录态数据表"
            });
          }
          const cols =
            tbl.columns && typeof tbl.columns === "object" && !Array.isArray(tbl.columns)
              ? (tbl.columns as Record<string, unknown>)
              : {};
          for (const colName of Object.values(cols)) {
            if (typeof colName === "string" && REDLINE_SECRET_RE.test(colName)) {
              issues.push({
                code: "SENSITIVE",
                severity: "error",
                pointer: `/sources/${sourceId}/tables`,
                sourceId,
                message: locale === "en" ? "Blocked by safety rule: credential or auth columns are forbidden" : "触发安全拦截：禁止读取疑似凭据或登录态列"
              });
            }
          }
        }
      } else if (src.kind === "workspaceAssets") {
        const baseObj =
          src.base && typeof src.base === "object" && !Array.isArray(src.base)
            ? (src.base as Record<string, unknown>)
            : null;
        const rootId = baseObj && typeof baseObj.rootId === "string" ? baseObj.rootId : "";
        const role = declaredRoots.get(rootId);
        if (role !== "workspace" && role !== "globalAssets") {
          issues.push({
            code: "SCOPE",
            severity: "error",
            pointer: `/sources/${sourceId}/base/rootId`,
            sourceId,
            message: locale === "en" ? "workspaceAssets must bind a workspace or globalAssets root" : "workspaceAssets 必须绑定 workspace 或 globalAssets 根目录"
          });
        }
        if (src.gitWip === true && role !== "workspace") {
          issues.push({
            code: "SCOPE",
            severity: "error",
            pointer: `/sources/${sourceId}/gitWip`,
            sourceId,
            message: locale === "en" ? "gitWip can only be enabled on a workspace root" : "gitWip 仅允许在 workspace 根目录下启用"
          });
        }
      } else {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: `/sources/${sourceId}/kind`,
          sourceId,
          message: locale === "en" ? "source.kind must be textLog, sqliteSlice, or workspaceAssets" : "source.kind 仅支持 textLog / sqliteSlice / workspaceAssets"
        });
      }
    }
  }

  if (obj.options && typeof obj.options === "object" && !Array.isArray(obj.options)) {
    const opts = obj.options as Record<string, unknown>;
    const retain =
      opts.retain && typeof opts.retain === "object" && !Array.isArray(opts.retain)
        ? (opts.retain as Record<string, unknown>)
        : null;
    if (retain && retain.rollbackSnapshots !== undefined) {
      const n = retain.rollbackSnapshots;
      if (typeof n !== "number" || !Number.isInteger(n) || n < 1 || n > 1000) {
        issues.push({
          code: "SCHEMA",
          severity: "error",
          pointer: "/options/retain/rollbackSnapshots",
          message: locale === "en" ? "retain.rollbackSnapshots must be an integer between 1 and 1000" : "retain.rollbackSnapshots 必须为 1–1000 之间的整数"
        });
      }
    }
  }

  return {
    valid: issues.every((item) => item.severity !== "error"),
    adapterId,
    issues
  };
}
