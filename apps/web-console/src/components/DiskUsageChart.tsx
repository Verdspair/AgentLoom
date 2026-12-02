import { BarChart } from "echarts/charts";
import {
  GridComponent,
  LegendComponent,
  TooltipComponent
} from "echarts/components";
import * as echarts from "echarts/core";
import { CanvasRenderer } from "echarts/renderers";
import { useEffect, useRef } from "react";
import { useConsoleStore } from "../store/consoleStore";
import type { DeviceDiskUsage } from "../types/loom";

echarts.use([BarChart, GridComponent, TooltipComponent, LegendComponent, CanvasRenderer]);

export function DiskUsageChart({ data }: { data: DeviceDiskUsage[] }) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const resolvedDark = useConsoleStore((s) => s.resolvedDark);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) {
      return;
    }
    const chart = echarts.init(el);
    const axisColor = resolvedDark ? "#94a3b8" : "#4b5563";
    const splitColor = resolvedDark ? "#232c3f" : "#e5e7eb";

    chart.setOption({
      tooltip: {
        trigger: "axis",
        axisPointer: { type: "shadow" }
      },
      legend: {
        top: 0,
        textStyle: { color: axisColor, fontSize: 12 }
      },
      grid: {
        left: 112,
        right: 20,
        top: 34,
        bottom: 24
      },
      xAxis: {
        type: "value",
        name: "MB",
        nameTextStyle: { color: axisColor, fontSize: 11 },
        axisLabel: { color: axisColor, fontSize: 11 },
        splitLine: { lineStyle: { color: splitColor } }
      },
      yAxis: {
        type: "category",
        data: data.map((item) => item.deviceName),
        axisLabel: { color: axisColor, fontSize: 12 }
      },
      series: [
        {
          name: "会话日志",
          type: "bar",
          stack: "total",
          barWidth: 18,
          itemStyle: { color: "#6366f1", borderRadius: [0, 0, 0, 0] },
          data: data.map((item) => item.sessionsMB)
        },
        {
          name: "大附件",
          type: "bar",
          stack: "total",
          itemStyle: { color: "#0ea5e9" },
          data: data.map((item) => item.attachmentsMB)
        },
        {
          name: "回滚快照",
          type: "bar",
          stack: "total",
          itemStyle: { color: "#10b981" },
          data: data.map((item) => item.snapshotsMB)
        },
        {
          name: "索引缓存",
          type: "bar",
          stack: "total",
          itemStyle: { color: "#f59e0b", borderRadius: [0, 4, 4, 0] },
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
  }, [data, resolvedDark]);

  return <div ref={containerRef} className="h-56 w-full" />;
}
