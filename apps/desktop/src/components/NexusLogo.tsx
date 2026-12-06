import React, { useId } from "react";

export interface NexusLogoProps {
  /** Pixel width & height (defaults to 32). */
  size?: number;
  /**
   * - `"badge"`: macOS Tahoe obsidian liquid-glass squircle housing + folded prism "N".
   * - `"mark"`: pure transparent folded-glass prism "N" for compact toolbars & headers.
   */
  variant?: "badge" | "mark";
  /** Subtle breathing crystal sheen (respects `prefers-reduced-motion`). */
  animated?: boolean;
  className?: string;
  title?: string;
  "aria-label"?: string;
}

const SQUIRCLE_PATH =
  "M 40 4 H 88 C 110.5 4 124 17.5 124 40 V 88 C 124 110.5 110.5 124 88 124 H 40 C 17.5 124 4 110.5 4 88 V 40 C 4 17.5 17.5 4 40 4 Z";

const SQUIRCLE_RIM_PATH =
  "M 40 4.6 H 88 C 110.1 4.6 123.4 17.9 123.4 40 V 88 C 123.4 110.1 110.1 123.4 88 123.4 H 40 C 17.9 123.4 4.6 110.1 4.6 88 V 40 C 4.6 17.9 17.9 4.6 40 4.6 Z";

export const NexusLogo: React.FC<NexusLogoProps> = ({
  size = 32,
  variant = "badge",
  animated = false,
  className,
  title,
  "aria-label": ariaLabel,
}) => {
  const rawId = useId();
  const uid = rawId.replace(/[^a-zA-Z0-9_-]/g, "");

  const isMark = variant === "mark";
  const resolvedSize = Math.max(12, Math.round(size));
  const accessibleLabel = ariaLabel ?? title;

  const ids = {
    bg: `${uid}-bg`,
    bloomBlue: `${uid}-bloom-blue`,
    bloomCyan: `${uid}-bloom-cyan`,
    dome: `${uid}-dome`,
    rim: `${uid}-rim`,
    clip: `${uid}-squircle-clip`,
    pillarL: `${uid}-pillar-l`,
    pillarR: `${uid}-pillar-r`,
    bridgeHi: `${uid}-bridge-hi`,
    bridgeLo: `${uid}-bridge-lo`,
    nodeHalo: `${uid}-node-halo`,
    nodeDiamond: `${uid}-node-diamond`,
  };

  const rootClassName = [
    "nx-logo",
    isMark ? "is-mark" : "is-badge",
    animated ? "is-animated" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <span
      className={rootClassName}
      style={{ width: resolvedSize, height: resolvedSize }}
      data-logo-variant={variant}
      title={title}
    >
      <svg
        className="nx-logo-svg"
        width={resolvedSize}
        height={resolvedSize}
        viewBox={isMark ? "24 23 80 82" : "0 0 128 128"}
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        role={accessibleLabel ? "img" : undefined}
        aria-label={accessibleLabel}
        aria-hidden={accessibleLabel ? undefined : true}
        focusable="false"
      >
        <defs>
          {!isMark && (
            <>
              <linearGradient
                id={ids.bg}
                x1="18"
                y1="6"
                x2="112"
                y2="122"
                gradientUnits="userSpaceOnUse"
              >
                <stop offset="0%" stopColor="#0A1020" />
                <stop offset="52%" stopColor="#0E1830" />
                <stop offset="100%" stopColor="#13203B" />
              </linearGradient>

              <radialGradient
                id={ids.bloomBlue}
                cx="0"
                cy="0"
                r="1"
                gradientUnits="userSpaceOnUse"
                gradientTransform="translate(30 22) rotate(42) scale(72 62)"
              >
                <stop offset="0%" stopColor="#5A94FF" stopOpacity="0.30" />
                <stop offset="55%" stopColor="#5A94FF" stopOpacity="0.08" />
                <stop offset="100%" stopColor="#5A94FF" stopOpacity="0" />
              </radialGradient>

              <radialGradient
                id={ids.bloomCyan}
                cx="0"
                cy="0"
                r="1"
                gradientUnits="userSpaceOnUse"
                gradientTransform="translate(100 106) rotate(-135) scale(68 58)"
              >
                <stop offset="0%" stopColor="#3BE8D0" stopOpacity="0.26" />
                <stop offset="58%" stopColor="#3BE8D0" stopOpacity="0.06" />
                <stop offset="100%" stopColor="#3BE8D0" stopOpacity="0" />
              </radialGradient>

              <linearGradient
                id={ids.dome}
                x1="64"
                y1="5"
                x2="64"
                y2="54"
                gradientUnits="userSpaceOnUse"
              >
                <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.16" />
                <stop offset="48%" stopColor="#BFD9FF" stopOpacity="0.04" />
                <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
              </linearGradient>

              <linearGradient
                id={ids.rim}
                x1="64"
                y1="4"
                x2="64"
                y2="124"
                gradientUnits="userSpaceOnUse"
              >
                <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.48" />
                <stop offset="28%" stopColor="#9CC4FF" stopOpacity="0.18" />
                <stop offset="76%" stopColor="#4A79B8" stopOpacity="0.12" />
                <stop offset="100%" stopColor="#3BE8D0" stopOpacity="0.28" />
              </linearGradient>

              <clipPath id={ids.clip}>
                <path d={SQUIRCLE_PATH} />
              </clipPath>
            </>
          )}

          <linearGradient
            id={ids.pillarL}
            x1="38"
            y1="30"
            x2="40"
            y2="98"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor={isMark ? "#70A4FF" : "#EDF4FF"} />
            <stop offset="48%" stopColor={isMark ? "#4881F2" : "#9AC1FF"} />
            <stop offset="100%" stopColor={isMark ? "#2D5AC9" : "#5B86DB"} />
          </linearGradient>

          <linearGradient
            id={ids.pillarR}
            x1="90"
            y1="30"
            x2="88"
            y2="98"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor={isMark ? "#46E8D3" : "#C9FFF6"} />
            <stop offset="50%" stopColor={isMark ? "#25CBBF" : "#58DFD1"} />
            <stop offset="100%" stopColor={isMark ? "#1686A3" : "#2792AF"} />
          </linearGradient>

          <linearGradient
            id={ids.bridgeHi}
            x1="40"
            y1="30"
            x2="90"
            y2="98"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor="#76ACFF" />
            <stop offset="48%" stopColor="#5A94FF" />
            <stop offset="100%" stopColor="#3BE8D0" />
          </linearGradient>

          <linearGradient
            id={ids.bridgeLo}
            x1="36"
            y1="32"
            x2="86"
            y2="98"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor="#356CE0" />
            <stop offset="52%" stopColor="#2E8AE0" />
            <stop offset="100%" stopColor="#1DBCA9" />
          </linearGradient>

          <radialGradient
            id={ids.nodeHalo}
            cx="64"
            cy="64"
            r="15"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor="#E6FFFF" stopOpacity={isMark ? "0.62" : "0.74"} />
            <stop offset="42%" stopColor="#60D9FF" stopOpacity="0.28" />
            <stop offset="100%" stopColor="#3BE8D0" stopOpacity="0" />
          </radialGradient>

          <linearGradient
            id={ids.nodeDiamond}
            x1="64"
            y1="57"
            x2="64"
            y2="71"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor="#FFFFFF" />
            <stop offset="55%" stopColor="#B9F6FF" />
            <stop offset="100%" stopColor="#5A94FF" />
          </linearGradient>
        </defs>

        {!isMark && (
          <>
            <g clipPath={`url(#${ids.clip})`}>
              <rect x="4" y="4" width="120" height="120" fill={`url(#${ids.bg})`} />
              <rect
                x="4"
                y="4"
                width="120"
                height="120"
                fill={`url(#${ids.bloomBlue})`}
                className="nx-logo-bloom"
              />
              <rect
                x="4"
                y="4"
                width="120"
                height="120"
                fill={`url(#${ids.bloomCyan})`}
                className="nx-logo-bloom"
              />
              <path
                d="M 10 4 H 118 V 36 C 98 48 30 48 10 36 Z"
                fill={`url(#${ids.dome})`}
                className="nx-logo-sheen"
              />
            </g>
            <path d={SQUIRCLE_RIM_PATH} stroke={`url(#${ids.rim})`} strokeWidth="1.2" />
          </>
        )}

        <g className="nx-logo-prism">
          {/* Left Vertical Crystal Pillar */}
          <path
            d="M 35.5 31 H 46 V 97 H 35.5 C 33.57 97 32 95.43 32 93.5 V 34.5 C 32 32.57 33.57 31 35.5 31 Z"
            fill={`url(#${ids.pillarL})`}
          />
          <path
            d="M 35.5 31.6 H 38.2 V 96.4 H 35.5 C 33.9 96.4 32.6 95.1 32.6 93.5 V 34.5 C 32.6 32.9 33.9 31.6 35.5 31.6 Z"
            fill="#FFFFFF"
            fillOpacity={isMark ? "0.28" : "0.24"}
          />

          {/* Right Vertical Crystal Pillar */}
          <path
            d="M 82 31 H 92.5 C 94.43 31 96 32.57 96 34.5 V 93.5 C 96 95.43 94.43 97 92.5 97 H 82 V 31 Z"
            fill={`url(#${ids.pillarR})`}
          />
          <path
            d="M 89.8 31.6 H 92.5 C 94.1 31.6 95.4 32.9 95.4 34.5 V 93.5 C 95.4 95.1 94.1 96.4 92.5 96.4 H 89.8 V 31.6 Z"
            fill="#FFFFFF"
            fillOpacity={isMark ? "0.24" : "0.20"}
          />

          {/* Folded Glass Depth Shadows */}
          <path
            d="M 46 46.5 L 55.5 60.5 L 46 60.5 Z"
            fill="#070E1E"
            fillOpacity={isMark ? "0.28" : "0.46"}
          />
          <path
            d="M 82 81.5 L 72.5 67.5 L 82 67.5 Z"
            fill="#070E1E"
            fillOpacity={isMark ? "0.28" : "0.46"}
          />

          {/* Diagonal Energy Prism Bridge */}
          <path d="M 35.5 31 L 42 31 L 86 97 L 79.5 97 Z" fill={`url(#${ids.bridgeLo})`} />
          <path d="M 42 31 L 48.5 31 L 92.5 97 L 86 97 Z" fill={`url(#${ids.bridgeHi})`} />
          <line
            x1="42"
            y1="31.5"
            x2="86"
            y2="96.5"
            stroke="#FFFFFF"
            strokeOpacity="0.46"
            strokeWidth="1"
            strokeLinecap="round"
          />

          {/* Central Crystal Refraction Node */}
          <g className="nx-logo-node">
            <circle cx="64" cy="64" r="14" fill={`url(#${ids.nodeHalo})`} />
            <path
              d="M 64 57.5 L 68.4 64 L 64 70.5 L 59.6 64 Z"
              fill={`url(#${ids.nodeDiamond})`}
              stroke="#FFFFFF"
              strokeOpacity="0.7"
              strokeWidth="0.7"
            />
            <circle cx="64" cy="64" r="1.75" fill="#FFFFFF" />
          </g>
        </g>
      </svg>
    </span>
  );
};

export default NexusLogo;
