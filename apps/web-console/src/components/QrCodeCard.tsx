import QRCode from "qrcode";
import { useMemo } from "react";

interface QrCodeCardProps {
  value: string;
  size?: number;
}

export function QrCodeCard({ value, size = 148 }: QrCodeCardProps) {
  const matrix = useMemo(() => {
    try {
      const qr = QRCode.create(value, { errorCorrectionLevel: "M" });
      const count = qr.modules.size;
      const cells: Array<{ x: number; y: number }> = [];
      for (let y = 0; y < count; y += 1) {
        for (let x = 0; x < count; x += 1) {
          if (qr.modules.get(x, y)) {
            cells.push({ x, y });
          }
        }
      }
      return { count, cells };
    } catch {
      return null;
    }
  }, [value]);

  if (!matrix) {
    return null;
  }

  const pad = 2;
  const viewSize = matrix.count + pad * 2;

  return (
    <div className="inline-flex shrink-0 items-center justify-center rounded-xl border border-[var(--loom-border)] bg-white p-2.5">
      <svg
        xmlns="http://www.w3.org/2000/svg"
        width={size}
        height={size}
        viewBox={`0 0 ${viewSize} ${viewSize}`}
        shapeRendering="crispEdges"
        role="img"
        aria-label={`扫码打开 ${value}`}
      >
        <rect width={viewSize} height={viewSize} fill="#FFFFFF" />
        {matrix.cells.map((cell) => (
          <rect
            key={`${cell.x}-${cell.y}`}
            x={cell.x + pad}
            y={cell.y + pad}
            width={1}
            height={1}
            fill="#111110"
          />
        ))}
      </svg>
    </div>
  );
}
