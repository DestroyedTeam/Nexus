import React, { useEffect, useState } from "react";

export interface EntityMonogramTileProps {
  code: string;
  tone?: "teal" | "blue" | "amber" | "emerald";
  /** Optional dynamic icon URL or data URI (RWI macOS app, MCP favicon, Skill SVG/PNG). */
  iconUrl?: string | null;
  /** Optional crisp Lucide vector fallback rendered when `iconUrl` is missing or fails to load. */
  fallbackIcon?: React.ReactNode;
  alt?: string;
  size?: "sm" | "md";
  className?: string;
}

/**
 * UI Quality OS (`uios-studio` WO-02) 100% Symmetric Continuous-Squircle Entity Tile.
 * Supports dynamic `iconUrl` (RWI live app / MCP service / Skill asset) with smooth
 * `onError` fallback to a semantic vector icon or symmetric 2-letter monogram.
 */
export const EntityMonogramTile: React.FC<EntityMonogramTileProps> = ({
  code,
  tone = "teal",
  iconUrl,
  fallbackIcon,
  alt = "",
  size = "md",
  className,
}) => {
  const [imgFailed, setImgFailed] = useState(false);

  useEffect(() => {
    setImgFailed(false);
  }, [iconUrl]);

  const trimmedUrl = iconUrl?.trim() ?? "";
  const showImage = trimmedUrl.length > 0 && !imgFailed;
  const classes = [
    "nx-monogram-tile",
    `tone-${tone}`,
    size === "sm" ? "is-sm" : "",
    showImage ? "has-dynamic-icon" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <span className={classes} aria-hidden={!alt}>
      {showImage ? (
        <img
          src={trimmedUrl}
          alt={alt}
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setImgFailed(true)}
          style={{
            width: "100%",
            height: "100%",
            objectFit: "cover",
            borderRadius: "inherit",
            display: "block",
          }}
        />
      ) : fallbackIcon ? (
        fallbackIcon
      ) : (
        code.slice(0, 2).toUpperCase()
      )}
    </span>
  );
};

export function resolveEntityMonogram(key: string): {
  code: string;
  tone: "teal" | "blue" | "amber" | "emerald";
} {
  const lower = key
    .toLowerCase()
    .replace(/\.claude-plugin\b/g, "")
    .replace(/\bskill\.md\b/g, "");
  if (lower.includes("rust")) {
    return { code: "RS", tone: "amber" };
  }
  if (lower.includes("postgres")) {
    return { code: "PG", tone: "blue" };
  }
  if (lower.includes("github")) {
    return { code: "GH", tone: "emerald" };
  }
  if (lower.includes("ax") || key.toLowerCase().includes("skill")) {
    return { code: "AX", tone: "teal" };
  }
  if (lower.includes("anthropic") || lower.includes("claude")) {
    return { code: "AN", tone: "amber" };
  }
  if (lower.includes("openai") || lower.includes("gpt")) {
    return { code: "OA", tone: "emerald" };
  }
  if (lower.includes("gemini") || lower.includes("google")) {
    return { code: "GM", tone: "blue" };
  }
  if (lower.includes("deepseek")) {
    return { code: "DS", tone: "teal" };
  }
  const letters = lower.replace(/[^a-zA-Z0-9]/g, "").slice(0, 2).toUpperCase() || "NX";
  return { code: letters, tone: "teal" };
}
