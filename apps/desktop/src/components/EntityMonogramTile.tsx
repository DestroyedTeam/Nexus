import React from "react";

export interface EntityMonogramTileProps {
  code: string;
  tone?: "teal" | "blue" | "amber" | "emerald";
}

/**
 * UI Quality OS (`uios-studio` WO-02) 100% Symmetric `32×32px` Continuous-Squircle Monogram Tile.
 * Ensures uniform visual weight and container geometry across every L2 Provider and Marketplace Package.
 */
export const EntityMonogramTile: React.FC<EntityMonogramTileProps> = ({
  code,
  tone = "teal",
}) => {
  return (
    <span className={`nx-monogram-tile tone-${tone}`} aria-hidden="true">
      {code.slice(0, 2).toUpperCase()}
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
