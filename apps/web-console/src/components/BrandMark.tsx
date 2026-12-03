import { useId } from "react";

interface BrandMarkProps {
  className?: string;
}

export function BrandMark({ className = "h-6 w-6" }: BrandMarkProps) {
  const uid = useId().replace(/:/g, "");
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 512 512"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`${uid}-bg`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#FAF8F4" />
          <stop offset="100%" stopColor="#EFECE4" />
        </linearGradient>
        <linearGradient id={`${uid}-ink`} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#22211F" />
          <stop offset="100%" stopColor="#10100F" />
        </linearGradient>
        <linearGradient id={`${uid}-stone`} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#5E5953" />
          <stop offset="100%" stopColor="#2C2926" />
        </linearGradient>
        <linearGradient id={`${uid}-verm`} x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#D94B2B" />
          <stop offset="100%" stopColor="#F0724E" />
        </linearGradient>
        <linearGradient id={`${uid}-vtop`} x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#E86543" />
          <stop offset="100%" stopColor="#D94B2B" />
        </linearGradient>
      </defs>
      <rect
        x="16"
        y="16"
        width="480"
        height="480"
        rx="112"
        fill={`url(#${uid}-bg)`}
        stroke="#DDD8CC"
        strokeWidth="4"
      />
      <polygon points="230,102 294,102 370,294 310,294" fill={`url(#${uid}-stone)`} />
      <polygon points="96,244 218,221 210,247 104,267" fill={`url(#${uid}-vtop)`} />
      <polygon points="108,281 206,263 198,289 116,304" fill={`url(#${uid}-verm)`} />
      <polygon points="196,225 408,186 382,250 184,287" fill={`url(#${uid}-verm)`} />
      <polygon points="292,265 358,253 367,276 301,284" fill="#141413" opacity="0.16" />
      <polygon points="174,214 244,201 212,312 142,325" fill="#F4F1EA" />
      <polygon points="230,102 294,102 198,386 128,386" fill={`url(#${uid}-ink)`} />
      <polygon points="128,386 198,324 388,324 342,386" fill={`url(#${uid}-stone)`} />
      <polygon points="128,386 198,324 198,386" fill="#0B0B0A" opacity="0.22" />
    </svg>
  );
}
