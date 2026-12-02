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
import type { MeshDevice, MeshEdge } from "../types/loom";

interface DeviceNodeData extends Record<string, unknown> {
  device: MeshDevice;
  selected: boolean;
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

function platformLabel(platform: string): string {
  switch (platform) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    case "wsl2":
      return "WSL2";
    case "android-apk":
    case "android":
      return "Android";
    case "android-termux":
      return "Termux";
    default:
      return platform || "局域网设备";
  }
}

function DeviceNodeCard({ data }: NodeProps<DeviceFlowNode>) {
  const { device, selected } = data;

  return (
    <div
      className={`min-w-[210px] rounded-2xl border px-3.5 py-3 shadow-xs transition-all ${
        selected
          ? "border-[var(--loom-accent)] bg-[var(--loom-surface)] ring-2 ring-[var(--loom-accent)]/25"
          : "border-[var(--loom-border)] bg-[var(--loom-surface)]"
      }`}
    >
      <Handle type="target" position={Position.Left} className="!h-2 !w-2 !bg-[var(--loom-accent)]" />
      <Handle type="source" position={Position.Right} className="!h-2 !w-2 !bg-[var(--loom-accent)]" />
      <Handle type="target" position={Position.Top} className="!h-2 !w-2 !bg-[var(--loom-accent)]" />
      <Handle type="source" position={Position.Bottom} className="!h-2 !w-2 !bg-[var(--loom-accent)]" />

      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-[var(--loom-text)]">
          <span className="flex h-7 w-7 items-center justify-center rounded-xl bg-[var(--loom-surface-subtle)] text-[var(--loom-accent)]">
            {platformIcon(device.platform)}
          </span>
          <div>
            <div className="flex items-center gap-1.5 text-xs font-semibold">
              <span>{device.deviceName}</span>
              {device.isLocal && (
                <span className="rounded bg-[var(--loom-accent-soft)] px-1.5 py-0.5 text-[10px] text-[var(--loom-accent-text)]">
                  本机
                </span>
              )}
            </div>
            <div className="text-[11px] text-[var(--loom-text-muted)]">
              {platformLabel(device.platform)}
            </div>
          </div>
        </div>
        <span
          className={`h-2.5 w-2.5 rounded-full ${
            device.online ? "bg-[var(--loom-success)]" : "bg-[var(--loom-text-muted)]"
          }`}
        />
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        <span
          className={`rounded-full px-2 py-0.5 text-[10px] font-medium ${
            device.online
              ? "bg-[var(--loom-success-soft)] text-[var(--loom-success)]"
              : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
          }`}
        >
          {device.online ? "在线直连" : "离线"}
        </span>
        {device.latencyMs !== null && !device.isLocal && (
          <span className="rounded-full bg-[var(--loom-info-soft)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--loom-info)]">
            {device.latencyMs} ms
          </span>
        )}
      </div>

      <div className="mt-2 truncate font-mono text-[10px] text-[var(--loom-text-muted)]">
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
  onSelectDevice
}: {
  devices: MeshDevice[];
  edges: MeshEdge[];
  selectedDeviceId: string | null;
  onSelectDevice: (deviceId: string) => void;
}) {
  const flowNodes = useMemo<DeviceFlowNode[]>(() => {
    const locals = devices.filter((d) => d.isLocal);
    const remotes = devices.filter((d) => !d.isLocal);
    const ordered = [...locals, ...remotes];

    return ordered.map((device, idx) => {
      const position = device.isLocal
        ? { x: 40, y: Math.max(40, ((remotes.length - 1) * 135) / 2) }
        : {
            x: 370 + Math.floor((idx - 1) / 3) * 280,
            y: 20 + ((idx - 1) % 3) * 135
          };

      return {
        id: device.deviceId,
        type: "deviceNode",
        position,
        data: {
          device,
          selected: selectedDeviceId === device.deviceId
        }
      };
    });
  }, [devices, selectedDeviceId]);

  const flowEdges = useMemo<Edge[]>(() => {
    return edges.map((edge) => {
      const stroke = edge.state === "direct" ? "#10b981" : "#94a3b8";
      const label =
        edge.latencyMs !== null ? `${edge.protocolLabel} · ${edge.latencyMs}ms` : edge.protocolLabel;
      return {
        id: edge.id,
        source: edge.source,
        target: edge.target,
        label,
        animated: edge.state === "direct",
        style: {
          stroke,
          strokeWidth: 2,
          strokeDasharray: edge.state === "offline" ? "5 4" : undefined
        },
        labelStyle: {
          fontSize: 11,
          fill: "#64748b",
          fontWeight: 500
        },
        markerEnd: {
          type: MarkerType.ArrowClosed,
          color: stroke,
          width: 14,
          height: 14
        }
      };
    });
  }, [edges]);

  return (
    <div className="h-[380px] w-full overflow-hidden rounded-2xl border border-[var(--loom-border)]">
      <ReactFlow
        nodes={flowNodes}
        edges={flowEdges}
        nodeTypes={NODE_TYPES}
        onNodeClick={(_, node) => onSelectDevice(node.id)}
        fitView
        fitViewOptions={{ padding: 0.2 }}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={20} size={1} />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
