import { BarChart } from "echarts/charts";
import {
  GridComponent,
  LegendComponent,
  TooltipComponent
} from "echarts/components";
import * as echarts from "echarts/core";
import { CanvasRenderer } from "echarts/renderers";
import { useEffect, useRef } from "react";
import { useI18n } from "../lib/i18n";
import { useConsoleStore } from "../store/consoleStore";
import type { DeviceDiskUsage } from "../types/loom";

echarts.use([BarChart, GridComponent, TooltipComponent, LegendComponent, CanvasRenderer]);

export function DiskUsageChart({ data }: { data: DeviceDiskUsage[] }) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const resolvedDark = useConsoleStore((s) => s.resolvedDark);
  const { t } = useI18n();

  const sessionsLabel = t("chart.sessions");
  const attachmentsLabel = t("chart.attachments");
  const snapshotsLabel = t("chart.snapshots");
  const cacheLabel = t("chart.cache");

  useEffect(() => {
    const el = containerRef.current;
    if (!el) {
      return;
    }
    const chart = echarts.init(el);
    const axisColor = resolvedDark ? "#a1a1aa" : "#52525b";
    const splitColor = resolvedDark ? "rgba(255,255,255,0.08)" : "#e5e7eb";

    chart.setOption({
      tooltip: {
        trigger: "axis",
        axisPointer: { type: "shadow" }
      },
      legend: {
        top: 0,
        left: 0,
        itemWidth: 10,
        itemHeight: 10,
        textStyle: { color: axisColor, fontSize: 12 }
      },
      grid: {
        left: 112,
        right: 24,
        top: 36,
        bottom: 24
      },
      xAxis: {
        type: "value",
        name: "MB",
        nameTextStyle: { color: axisColor, fontSize: 12 },
        axisLabel: { color: axisColor, fontSize: 12 },
        splitLine: { lineStyle: { color: splitColor } }
      },
      yAxis: {
        type: "category",
        data: data.map((item) => item.deviceName),
        axisLabel: { color: axisColor, fontSize: 13 }
      },
      series: [
        {
          name: sessionsLabel,
          type: "bar",
          stack: "total",
          barWidth: 16,
          itemStyle: { color: resolvedDark ? "#3b82f6" : "#2563eb" },
          data: data.map((item) => item.sessionsMB)
        },
        {
          name: attachmentsLabel,
          type: "bar",
          stack: "total",
          itemStyle: { color: resolvedDark ? "#60a5fa" : "#64748b" },
          data: data.map((item) => item.attachmentsMB)
        },
        {
          name: snapshotsLabel,
          type: "bar",
          stack: "total",
          itemStyle: { color: resolvedDark ? "#22c55e" : "#16a34a" },
          data: data.map((item) => item.snapshotsMB)
        },
        {
          name: cacheLabel,
          type: "bar",
          stack: "total",
          itemStyle: { color: resolvedDark ? "#71717a" : "#cbd5e1", borderRadius: [0, 3, 3, 0] },
          data: data.map((item) => item.cacheMB)
        }
      ]
    });

    const handleResize = () => chart.resize();
    window.addEventListener("resize", handleResize);
    return () => {
      window.removeEventListener("resize", handleResize);
      chart.dispose();
    };
  }, [attachmentsLabel, cacheLabel, data, resolvedDark, sessionsLabel, snapshotsLabel]);

  return <div ref={containerRef} className="h-52 w-full" />;
}
