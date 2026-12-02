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
  ShieldCheck,
  Smartphone,
  Terminal
} from "lucide-react";
import { useMemo } from "react";
import type { DevicePlatform, MeshDevice, MeshEdge } from "../types/loom";

interface DeviceNodeData extends Record<string, unknown> {
  device: MeshDevice;
  selected: boolean;
}

type DeviceFlowNode = Node<DeviceNodeData, "deviceNode">;

function platformIcon(platform: DevicePlatform) {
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
      return <Smartphone className="h-4 w-4" />;
  }
}

function platformLabel(platform: DevicePlatform): string {
  switch (platform) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux / NAS";
    case "wsl2":
      return "WSL2 子节点";
    case "android-apk":
      return "Android APK";
    case "android-termux":
      return "Termux 独立沙箱";
  }
}

function DeviceNodeCard({ data }: NodeProps<DeviceFlowNode>) {
  const { device, selected } = data;
  const isBlind = Object.values(device.workspaceRoles).every(
    (role) => role === "BlindVault" || role === "None"
  );

  return (
    <div
      className={`min-w-[210px] rounded-2xl border px-3.5 py-3 shadow-xs transition-all ${
        selected
          ? "border-[var(--loom-accent)] bg-[var(--loom-surface)] ring-2 ring-[var(--loom-accent)]/25"
          : "border-[var(--loom-border)] bg-[var(--loom-surface)]"
      } ${device.revoked ? "opacity-55" : ""}`}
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
            device.revoked
              ? "bg-[var(--loom-danger)]"
              : device.online
                ? "bg-[var(--loom-success)]"
                : "bg-[var(--loom-text-muted)]"
          }`}
        />
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        {device.isAdminDevice && (
          <span className="inline-flex items-center gap-1 rounded-full bg-[var(--loom-success-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--loom-success)]">
            <ShieldCheck className="h-3 w-3" />
            {device.keychainTrusted ? "管理员(免登)" : "管理员"}
          </span>
        )}
        {isBlind && !device.revoked && (
          <span className="rounded-full bg-[var(--loom-info-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--loom-info)]">
            BlindVault
          </span>
        )}
        {device.revoked && (
          <span className="rounded-full bg-[var(--loom-danger-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--loom-danger)]">
            已永久吊销
          </span>
        )}
      </div>

      <div className="mt-2 truncate font-mono text-[10px] text-[var(--loom-text-muted)]">
        {device.spkiFingerprint}
      </div>
    </div>
  );
}

const NODE_TYPES = {
  deviceNode: DeviceNodeCard
};

const PRESET_POSITIONS: Record<string, { x: number; y: number }> = {
  dev_alice_mac: { x: 40, y: 80 },
  dev_alice_win: { x: 360, y: 20 },
  dev_alice_win_wsl: { x: 650, y: 20 },
  dev_alice_nas: { x: 360, y: 185 },
  dev_alice_android: { x: 40, y: 265 },
  dev_alice_termux: { x: 360, y: 330 }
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
    return devices.map((device, idx) => {
      const preset = PRESET_POSITIONS[device.deviceId] ?? {
        x: 650,
        y: 170 + (idx % 3) * 140
      };
      return {
        id: device.deviceId,
        type: "deviceNode",
        position: preset,
        data: {
          device,
          selected: selectedDeviceId === device.deviceId
        }
      };
    });
  }, [devices, selectedDeviceId]);

  const flowEdges = useMemo<Edge[]>(() => {
    return edges.map((edge) => {
      const stroke =
        edge.state === "direct"
          ? "#10b981"
          : edge.state === "sidecar"
            ? "#0ea5e9"
            : edge.state === "anchor"
              ? "#6366f1"
              : "#94a3b8";
      return {
        id: edge.id,
        source: edge.source,
        target: edge.target,
        label: edge.protocolLabel,
        animated: edge.state === "direct" || edge.state === "sidecar",
        style: {
          stroke,
          strokeWidth: 2,
          strokeDasharray: edge.state === "offline" || edge.state === "anchor" ? "5 4" : undefined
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
    <div className="h-[440px] w-full overflow-hidden rounded-2xl border border-[var(--loom-border)]">
      <ReactFlow
        nodes={flowNodes}
        edges={flowEdges}
        nodeTypes={NODE_TYPES}
        onNodeClick={(_, node) => onSelectDevice(node.id)}
        fitView
        fitViewOptions={{ padding: 0.18 }}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={20} size={1} />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
