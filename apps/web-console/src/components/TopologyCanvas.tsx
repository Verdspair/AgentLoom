import {
  Background,
  Controls,
  Handle,
  MarkerType,
  Position,
  ReactFlow,
  type Edge,
  type Node,
  type NodeProps
} from "@xyflow/react";
import {
  HardDrive,
  Laptop,
  Monitor,
  Smartphone,
  Terminal
} from "lucide-react";
import { useMemo } from "react";
import { translate, useI18n } from "../lib/i18n";
import type { MeshDevice, MeshEdge } from "../types/loom";
import { EmptyState } from "./StatusPrimitives";

interface DeviceNodeData extends Record<string, unknown> {
  device: MeshDevice;
  selected: boolean;
  interactivePolicy: boolean;
}

type DeviceFlowNode = Node<DeviceNodeData, "deviceNode">;

function platformIcon(platform: string) {
  switch (platform) {
    case "macos":
      return <Laptop className="h-4 w-4" />;
    case "windows":
      return <Monitor className="h-4 w-4" />;
    case "linux":
      return <HardDrive className="h-4 w-4" />;
    case "wsl2":
    case "android-termux":
      return <Terminal className="h-4 w-4" />;
    case "android-apk":
    case "android":
      return <Smartphone className="h-4 w-4" />;
    default:
      return <Laptop className="h-4 w-4" />;
  }
}

function platformLabel(
  platform: string,
  t: ReturnType<typeof useI18n>["t"]
): string {
  switch (platform) {
    case "macos":
      return t("platform.macos");
    case "windows":
      return t("platform.windows");
    case "linux":
      return t("platform.linux");
    case "wsl2":
      return "WSL2";
    case "android-apk":
    case "android":
      return t("platform.android");
    case "android-termux":
      return t("platform.android-termux");
    case "ios":
      return t("platform.ios");
    case "unknown":
      return t("platform.unknown");
    default:
      return platform || t("platform.unknown");
  }
}

function DeviceNodeCard({ data }: NodeProps<DeviceFlowNode>) {
  const { device, selected, interactivePolicy } = data;
  const { t } = useI18n();

  return (
    <div
      className={`min-w-[216px] rounded-xl border px-3.5 py-3 transition-colors ${
        selected
          ? "border-[var(--loom-accent)] bg-[var(--loom-surface)]"
          : "border-[var(--loom-border)] bg-[var(--loom-surface)]"
      } ${
        !device.isLocal && interactivePolicy
          ? "cursor-pointer hover:border-[var(--loom-border-strong)]"
          : ""
      }`}
    >
      <Handle type="target" position={Position.Left} className="!h-2 !w-2 !bg-[var(--loom-border-strong)]" />
      <Handle type="source" position={Position.Right} className="!h-2 !w-2 !bg-[var(--loom-border-strong)]" />
      <Handle type="target" position={Position.Top} className="!h-2 !w-2 !bg-[var(--loom-border-strong)]" />
      <Handle type="source" position={Position.Bottom} className="!h-2 !w-2 !bg-[var(--loom-border-strong)]" />

      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2.5 text-[var(--loom-text)]">
          <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)]">
            {platformIcon(device.platform)}
          </span>
          <div>
            <div className="text-[13px] font-medium">
              {device.deviceName}
              {device.isLocal && (
                <span className="ml-1.5 text-xs font-normal text-[var(--loom-text-muted)]">
                  {t("devices.localDeviceFallback")}
                </span>
              )}
            </div>
            <div className="text-xs text-[var(--loom-text-muted)]">
              {platformLabel(device.platform, t)}
              {device.latencyMs !== null && !device.isLocal ? ` · ${device.latencyMs} ms` : ""}
            </div>
          </div>
        </div>
        <span
          className={`h-2 w-2 rounded-full ${
            device.online ? "bg-[var(--loom-success)]" : "bg-[var(--loom-text-muted)]"
          }`}
        />
      </div>

      <div className="mt-2 truncate font-mono text-xs text-[var(--loom-text-muted)]">
        {device.endpointHint}
      </div>
    </div>
  );
}

const NODE_TYPES = {
  deviceNode: DeviceNodeCard
};

export function TopologyCanvas({
  devices,
  edges,
  selectedDeviceId,
  onSelectDevice,
  onOpenPeerPolicy
}: {
  devices: MeshDevice[];
  edges: MeshEdge[];
  selectedDeviceId: string | null;
  onSelectDevice: (deviceId: string) => void;
  onOpenPeerPolicy?: (peerId: string) => void;
}) {
  const { locale, t } = useI18n();

  const localDeviceIds = useMemo(
    () => new Set(devices.filter((d) => d.isLocal).map((d) => d.deviceId)),
    [devices]
  );

  const flowNodes = useMemo<DeviceFlowNode[]>(() => {
    const locals = devices.filter((d) => d.isLocal);
    const remotes = devices.filter((d) => !d.isLocal);
    const ordered = [...locals, ...remotes];

    return ordered.map((device, idx) => {
      const position = device.isLocal
        ? { x: 40, y: Math.max(40, ((remotes.length - 1) * 130) / 2) }
        : {
            x: 360 + Math.floor((idx - 1) / 3) * 280,
            y: 20 + ((idx - 1) % 3) * 130
          };

      return {
        id: device.deviceId,
        type: "deviceNode",
        position,
        data: {
          device,
          selected: selectedDeviceId === device.deviceId,
          interactivePolicy: Boolean(onOpenPeerPolicy)
        }
      };
    });
  }, [devices, onOpenPeerPolicy, selectedDeviceId]);

  const flowEdges = useMemo<Edge[]>(() => {
    return edges.map((edge) => {
      const direction = edge.direction ?? "bidirectional";
      const latencyOrOffline =
        edge.latencyMs !== null ? `${edge.latencyMs} ms` : translate(locale, "devices.offline");
      const isDirect = edge.state === "direct";

      let stroke = "#16a34a";
      let label = `⇄ ${latencyOrOffline}`;
      let animated = isDirect;
      let strokeDasharray: string | undefined = edge.state === "offline" ? "4 4" : undefined;
      let includeStart = true;
      let includeEnd = true;

      if (direction === "paused") {
        stroke = "#9ca3af";
        label = `⏸ ${t("devices.dirPaused")}`;
        animated = false;
        strokeDasharray = "4 4";
        includeStart = false;
        includeEnd = false;
      } else if (direction === "send_only") {
        stroke = "#d97706";
        label = `→ ${latencyOrOffline}`;
        animated = isDirect;
        includeStart = false;
        includeEnd = true;
      } else if (direction === "receive_only") {
        stroke = "#2563eb";
        label = `← ${latencyOrOffline}`;
        animated = isDirect;
        includeStart = true;
        includeEnd = false;
      }

      const arrowMarker = {
        type: MarkerType.ArrowClosed,
        color: stroke,
        width: 12,
        height: 12
      };

      return {
        id: edge.id,
        source: edge.source,
        target: edge.target,
        label,
        animated,
        interactionWidth: 20,
        style: {
          stroke,
          strokeWidth: 1.75,
          strokeDasharray,
          cursor: onOpenPeerPolicy ? "pointer" : undefined
        },
        labelStyle: {
          fontSize: 11,
          fill: stroke,
          fontWeight: 500
        },
        labelBgStyle: {
          fill: "var(--loom-surface)",
          fillOpacity: 0.92
        },
        labelBgPadding: [6, 3] as [number, number],
        labelBgBorderRadius: 6,
        markerStart: includeStart ? arrowMarker : undefined,
        markerEnd: includeEnd ? arrowMarker : undefined
      };
    });
  }, [edges, locale, onOpenPeerPolicy, t]);

  if (devices.length === 0) {
    return (
      <div className="flex h-[460px] w-full items-center justify-center rounded-xl border border-[var(--loom-border)]">
        <EmptyState message={t("devices.topologyEmpty")} />
      </div>
    );
  }

  return (
    <div className="h-[460px] w-full overflow-hidden rounded-xl border border-[var(--loom-border)]">
      <ReactFlow
        nodes={flowNodes}
        edges={flowEdges}
        nodeTypes={NODE_TYPES}
        onNodeClick={(_, node) => {
          onSelectDevice(node.id);
          if (!node.data.device.isLocal) {
            onOpenPeerPolicy?.(node.id);
          }
        }}
        onEdgeClick={(_, edge) => {
          const peerId = localDeviceIds.has(edge.source)
            ? edge.target
            : localDeviceIds.has(edge.target)
              ? edge.source
              : edge.target;
          onSelectDevice(peerId);
          onOpenPeerPolicy?.(peerId);
        }}
        fitView
        fitViewOptions={{ padding: 0.2 }}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={22} size={1} />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
