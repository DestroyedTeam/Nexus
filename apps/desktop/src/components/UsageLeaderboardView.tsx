import React, { useMemo, useState } from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  BarChart3,
  Coins,
  Cpu,
  DatabaseZap,
  FolderGit2,
  Layers,
  Loader2,
  PiggyBank,
  RefreshCw,
  TrendingUp,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { GlassSelect, type GlassSelectOption } from "./GlassSelect";

export type UsageLeaderboardLocale = "zh-CN" | "en-US";

export type UsageTimeRange = "7d" | "30d" | "all";

export interface UsageDailyPoint {
  date: string;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  estimatedCostUsd: number;
  cacheSavedUsd?: number;
}

export interface UsageProjectRankItem {
  projectId: string;
  projectName: string;
  rootPath?: string | null;
  sessionCount: number;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  /** Standard formula: cached / (input + cached) * 100, clamped [0, 100] */
  cacheHitRatePct?: number;
  estimatedCostUsd: number;
  cacheSavedUsd: number;
  primaryModel?: string | null;
  byModelTokens?: Record<string, number>;
}

export interface UsageModelBreakdownItem {
  modelId: string;
  totalTokens: number;
  inputTokens?: number;
  outputTokens?: number;
  cachedTokens?: number;
  estimatedCostUsd?: number;
  sharePct?: number;
}

export interface UsageLeaderboardData {
  range: UsageTimeRange;
  totalEstimatedCostUsd: number;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCachedTokens: number;
  /** Standard formula: cached / (input + cached) * 100, clamped [0, 100] */
  cacheHitRatePct?: number;
  totalCacheSavedUsd: number;
  dailySeries: UsageDailyPoint[];
  projects: UsageProjectRankItem[];
  models?: UsageModelBreakdownItem[];
}

export interface UsageLeaderboardViewProps {
  open?: boolean;
  variant?: "page" | "modal";
  locale?: UsageLeaderboardLocale;
  data: UsageLeaderboardData | null;
  range?: UsageTimeRange;
  loading?: boolean;
  onChangeRange?: (range: UsageTimeRange) => void;
  onRefresh?: () => Promise<void> | void;
  onSelectProject?: (projectId: string) => void;
  onClose?: () => void;
}

const MODEL_PALETTE = [
  "#5c9bff",
  "#34d399",
  "#a78bfa",
  "#f59e0b",
  "#38bdf8",
  "#fb7185",
  "#2dd4bf",
];

/**
 * Standard cache hit rate formula: `cached / (input + cached)` strictly bounded in [0, 100].
 */
export function computeStandardCacheHitRatePct(inputTokens: number, cachedTokens: number): number {
  const safeIn = Number.isFinite(inputTokens) && inputTokens > 0 ? inputTokens : 0;
  const safeCached = Number.isFinite(cachedTokens) && cachedTokens > 0 ? cachedTokens : 0;
  const denom = safeIn + safeCached;
  if (denom <= 0) return 0;
  const pct = (safeCached / denom) * 100;
  return Math.max(0, Math.min(100, pct));
}

function formatTokensCompact(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(2)}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}k`;
  return String(Math.round(value));
}

function formatUsd(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "$0.00";
  if (value >= 100) return `$${value.toFixed(2)}`;
  if (value >= 1) return `$${value.toFixed(3)}`;
  return `$${value.toFixed(4)}`;
}

function formatAxisLabel(dateStr: string): string {
  const parts = dateStr.split("-");
  if (parts.length === 3) {
    return `${parts[1]}/${parts[2]}`;
  }
  return dateStr.length > 7 ? dateStr.slice(-5) : dateStr;
}

export const UsageLeaderboardView: React.FC<UsageLeaderboardViewProps> = ({
  open = true,
  variant = "page",
  locale = "zh-CN",
  data,
  range: controlledRange,
  loading = false,
  onChangeRange,
  onRefresh,
  onSelectProject,
  onClose,
}) => {
  const isEn = locale === "en-US";
  const [internalRange, setInternalRange] = useState<UsageTimeRange>(
    controlledRange ?? data?.range ?? "30d"
  );
  const effectiveRange = controlledRange ?? data?.range ?? internalRange;
  const [hoveredIdx, setHoveredIdx] = useState<number | null>(null);

  const handleRangeChange = (nextVal: string) => {
    const next = nextVal as UsageTimeRange;
    setInternalRange(next);
    onChangeRange?.(next);
  };

  const sortedProjects = useMemo(() => {
    if (!data?.projects) return [];
    return [...data.projects].sort((a, b) => b.estimatedCostUsd - a.estimatedCostUsd);
  }, [data?.projects]);

  const modelDistribution = useMemo<UsageModelBreakdownItem[]>(() => {
    if (!data) return [];
    if (data.models && data.models.length > 0) {
      const total = data.models.reduce((acc, m) => acc + Math.max(0, m.totalTokens), 0);
      return [...data.models]
        .sort((a, b) => b.totalTokens - a.totalTokens)
        .map((m) => ({
          ...m,
          sharePct:
            typeof m.sharePct === "number"
              ? Math.max(0, Math.min(100, m.sharePct))
              : total > 0
                ? (Math.max(0, m.totalTokens) / total) * 100
                : 0,
        }));
    }
    const map = new Map<string, number>();
    for (const p of data.projects) {
      if (p.byModelTokens) {
        for (const [modelId, tokens] of Object.entries(p.byModelTokens)) {
          if (tokens > 0) {
            map.set(modelId, (map.get(modelId) ?? 0) + tokens);
          }
        }
      } else if (p.primaryModel) {
        const totalProj = p.inputTokens + p.outputTokens + p.cachedTokens;
        if (totalProj > 0) {
          map.set(p.primaryModel, (map.get(p.primaryModel) ?? 0) + totalProj);
        }
      }
    }
    const entries = Array.from(map.entries()).sort((a, b) => b[1] - a[1]);
    const grandTotal = entries.reduce((acc, [, v]) => acc + v, 0);
    return entries.map(([modelId, totalTokens]) => ({
      modelId,
      totalTokens,
      sharePct: grandTotal > 0 ? (totalTokens / grandTotal) * 100 : 0,
    }));
  }, [data]);

  const totalInput = data?.totalInputTokens ?? 0;
  const totalOutput = data?.totalOutputTokens ?? 0;
  const totalCached = data?.totalCachedTokens ?? 0;
  const totalThroughput = totalInput + totalOutput;
  const globalCacheHitPct = useMemo(() => {
    // Always enforce standard formula bounds 0–100%
    if (totalInput > 0 || totalCached > 0) {
      return computeStandardCacheHitRatePct(totalInput, totalCached);
    }
    if (typeof data?.cacheHitRatePct === "number" && Number.isFinite(data.cacheHitRatePct)) {
      return Math.max(0, Math.min(100, data.cacheHitRatePct));
    }
    return 0;
  }, [data?.cacheHitRatePct, totalInput, totalCached]);

  const series = data?.dailySeries ?? [];

  // SVG Chart Geometry
  const chartGeom = useMemo(() => {
    const viewW = 720;
    const viewH = 228;
    const padL = 52;
    const padR = 54;
    const padT = 18;
    const padB = 30;
    const plotW = viewW - padL - padR;
    const plotH = viewH - padT - padB;

    const maxTokens = Math.max(
      1,
      ...series.map((pt) => Math.max(0, pt.inputTokens + pt.outputTokens + pt.cachedTokens))
    );
    const maxCost = Math.max(
      0.001,
      ...series.map((pt) => Math.max(0, pt.estimatedCostUsd))
    );

    const count = series.length;
    const slotW = count > 0 ? plotW / count : plotW;
    const barW = Math.max(6, Math.min(28, slotW * 0.56));

    const points = series.map((pt, idx) => {
      const totalTok = Math.max(0, pt.inputTokens + pt.outputTokens + pt.cachedTokens);
      const cachedTok = Math.max(0, pt.cachedTokens);
      const cx = padL + slotW * idx + slotW / 2;
      const barH = (totalTok / maxTokens) * plotH;
      const cachedBarH = (cachedTok / maxTokens) * plotH;
      const barY = padT + plotH - barH;
      const cachedBarY = padT + plotH - cachedBarH;
      const costY = padT + plotH - (Math.max(0, pt.estimatedCostUsd) / maxCost) * plotH;
      return {
        idx,
        pt,
        totalTok,
        cx,
        barX: cx - barW / 2,
        barW,
        barY,
        barH,
        cachedBarY,
        cachedBarH,
        costY,
        hitPct: computeStandardCacheHitRatePct(pt.inputTokens, pt.cachedTokens),
      };
    });

    const linePath =
      points.length > 0
        ? points.map((p, i) => `${i === 0 ? "M" : "L"} ${p.cx.toFixed(1)} ${p.costY.toFixed(1)}`).join(" ")
        : "";
    const areaPath =
      points.length > 0
        ? `${linePath} L ${points[points.length - 1].cx.toFixed(1)} ${(padT + plotH).toFixed(1)} L ${points[0].cx.toFixed(1)} ${(padT + plotH).toFixed(1)} Z`
        : "";

    return {
      viewW,
      viewH,
      padL,
      padR,
      padT,
      padB,
      plotW,
      plotH,
      maxTokens,
      maxCost,
      slotW,
      points,
      linePath,
      areaPath,
    };
  }, [series]);

  if (!open) return null;

  const rangeOptions: GlassSelectOption[] = [
    { value: "7d", label: isEn ? "Last 7 Days" : "近 7 天" },
    { value: "30d", label: isEn ? "Last 30 Days" : "近 30 天" },
    { value: "all", label: isEn ? "All Time" : "全部时间" },
  ];

  const hoveredPoint =
    hoveredIdx !== null && chartGeom.points[hoveredIdx] ? chartGeom.points[hoveredIdx] : null;

  const surface = (
    <section
      className={`nx-console-view nx-usage-console ${variant === "page" ? "is-page" : "is-modal"}`}
      role={variant === "modal" ? "dialog" : "region"}
      aria-modal={variant === "modal" ? "true" : undefined}
      {...axProps(
        "nx-usage-leaderboard-view",
        isEn ? "Project Usage & FinOps Leaderboard" : "项目消耗排行与 FinOps 面板"
      )}
    >
      {/* Header */}
      <header className="nx-console-header">
        <div className="nx-console-header-left">
          {onClose && (
            <button
              type="button"
              className="nx-secondary-btn nx-console-back-btn"
              onClick={onClose}
              {...axProps("nx-usage-btn-back", isEn ? "Back" : "返回工作台")}
            >
              <ArrowLeft size={14} strokeWidth={1.9} aria-hidden="true" />
              <span>{isEn ? "Back" : "返回"}</span>
            </button>
          )}
          <div className="nx-console-title-block">
            <div className="nx-console-title-row">
              <BarChart3 size={17} strokeWidth={1.85} aria-hidden="true" />
              <h2 className="nx-console-title">
                {isEn ? "Usage & FinOps Leaderboard" : "项目消耗排行与 FinOps"}
              </h2>
              <span className="nx-console-count-pill">
                {isEn
                  ? `${sortedProjects.length} projects`
                  : `${sortedProjects.length} 个项目`}
              </span>
            </div>
            <p className="nx-console-subtitle">
              {isEn
                ? "Real-time token throughput, standard prompt cache hit efficiency, and estimated USD cost across projects."
                : "全景追踪多项目估算费用、输入/输出 Token 吞吐、标准缓存命中率与主力模型分布。"}
            </p>
          </div>
        </div>

        <div className="nx-console-header-actions">
          <div className="nx-usage-range-select">
            <GlassSelect
              size="sm"
              className="is-full"
              value={effectiveRange}
              options={rangeOptions}
              aria-label={isEn ? "Time range" : "时间范围"}
              data-automation-id="nx-usage-select-range"
              onChange={handleRangeChange}
            />
          </div>

          {onRefresh && (
            <button
              type="button"
              className="nx-secondary-btn"
              disabled={loading}
              onClick={() => void onRefresh()}
              {...axProps("nx-usage-btn-refresh", isEn ? "Refresh metrics" : "刷新消耗统计")}
            >
              <RefreshCw
                size={13}
                strokeWidth={1.9}
                className={loading ? "nx-spin" : undefined}
                aria-hidden="true"
              />
              <span>{isEn ? "Refresh" : "刷新"}</span>
            </button>
          )}

          {onClose && variant === "modal" && (
            <button
              type="button"
              className="nx-icon-btn"
              onClick={onClose}
              aria-label={isEn ? "Close Usage Console" : "关闭消耗面板"}
            >
              <X size={16} strokeWidth={1.8} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>

      {/* Scrollable FinOps Dashboard Content */}
      <div className="nx-usage-scroll">
        {loading && !data ? (
          <div className="nx-console-loading-box">
            <Loader2 size={18} className="nx-spin" aria-hidden="true" />
            <span>{isEn ? "Aggregating FinOps telemetry…" : "正在聚合项目消耗与成本账本…"}</span>
          </div>
        ) : (
          <>
            {/* 1. Top 4 Liquid Glass KPI Cards */}
            <div className="nx-usage-kpi-grid">
              <article className="nx-usage-kpi-card is-cost">
                <div className="nx-usage-kpi-head">
                  <span className="nx-usage-kpi-label">
                    {isEn ? "Estimated Spend (USD)" : "总估算费用 (USD)"}
                  </span>
                  <span className="nx-usage-kpi-icon" aria-hidden="true">
                    <Coins size={14} strokeWidth={1.9} />
                  </span>
                </div>
                <strong className="nx-usage-kpi-value">
                  {formatUsd(data?.totalEstimatedCostUsd ?? 0)}
                </strong>
                <span className="nx-usage-kpi-sub">
                  {isEn
                    ? `Across ${sortedProjects.length} active projects`
                    : `覆盖 ${sortedProjects.length} 个统计项目`}
                </span>
              </article>

              <article className="nx-usage-kpi-card is-tokens">
                <div className="nx-usage-kpi-head">
                  <span className="nx-usage-kpi-label">
                    {isEn ? "Total Token Throughput" : "总 Token 吞吐"}
                  </span>
                  <span className="nx-usage-kpi-icon" aria-hidden="true">
                    <Cpu size={14} strokeWidth={1.9} />
                  </span>
                </div>
                <strong className="nx-usage-kpi-value">
                  {formatTokensCompact(totalThroughput)}
                </strong>
                <span className="nx-usage-kpi-sub nx-mono-sub">
                  {isEn ? "In" : "输入"} {formatTokensCompact(totalInput)} ·{" "}
                  {isEn ? "Out" : "输出"} {formatTokensCompact(totalOutput)}
                </span>
              </article>

              <article className="nx-usage-kpi-card is-cache">
                <div className="nx-usage-kpi-head">
                  <span className="nx-usage-kpi-label">
                    {isEn ? "Standard Cache Hit Rate" : "标准缓存命中率"}
                  </span>
                  <span className="nx-usage-kpi-icon" aria-hidden="true">
                    <DatabaseZap size={14} strokeWidth={1.9} />
                  </span>
                </div>
                <strong className="nx-usage-kpi-value">
                  {globalCacheHitPct.toFixed(1)}%
                </strong>
                <div className="nx-usage-kpi-meter" aria-hidden="true">
                  <span
                    className="nx-usage-kpi-meter-fill"
                    style={{ width: `${Math.min(100, Math.max(0, globalCacheHitPct))}%` }}
                  />
                </div>
                <span className="nx-usage-kpi-formula">
                  <code>cached / (input + cached)</code> · 0–100%
                </span>
              </article>

              <article className="nx-usage-kpi-card is-savings">
                <div className="nx-usage-kpi-head">
                  <span className="nx-usage-kpi-label">
                    {isEn ? "Est. Cache Savings (USD)" : "缓存节省估算 (USD)"}
                  </span>
                  <span className="nx-usage-kpi-icon" aria-hidden="true">
                    <PiggyBank size={14} strokeWidth={1.9} />
                  </span>
                </div>
                <strong className="nx-usage-kpi-value is-ok">
                  -{formatUsd(data?.totalCacheSavedUsd ?? 0)}
                </strong>
                <span className="nx-usage-kpi-sub nx-mono-sub">
                  {isEn ? "Cache Reads" : "缓存命中"} {formatTokensCompact(totalCached)}
                </span>
              </article>
            </div>

            {/* 2. Multi-Day Trend Chart (Dual-Axis SVG Bar + Line) */}
            <section className="nx-usage-panel">
              <div className="nx-usage-panel-head">
                <div className="nx-usage-panel-title-group">
                  <TrendingUp size={14} strokeWidth={1.9} aria-hidden="true" />
                  <h3>{isEn ? "Multi-Day Consumption Trend" : "多日消耗趋势图"}</h3>
                </div>
                <div className="nx-usage-chart-legend">
                  <span className="nx-usage-legend-item">
                    <span className="nx-usage-legend-swatch is-bar" />
                    <span>{isEn ? "Daily Tokens" : "每日 Token"}</span>
                  </span>
                  <span className="nx-usage-legend-item">
                    <span className="nx-usage-legend-swatch is-cache-bar" />
                    <span>{isEn ? "Cached Tokens" : "缓存命中"}</span>
                  </span>
                  <span className="nx-usage-legend-item">
                    <span className="nx-usage-legend-swatch is-line" />
                    <span>{isEn ? "Est. Cost (USD)" : "每日估算费用 (USD)"}</span>
                  </span>
                </div>
              </div>

              {series.length === 0 ? (
                <div className="nx-console-empty-state is-compact">
                  <TrendingUp size={20} strokeWidth={1.6} aria-hidden="true" />
                  <p>
                    {isEn
                      ? "No daily token telemetry recorded in this time range yet."
                      : "所选时间范围内暂无多日消耗明细记录。"}
                  </p>
                </div>
              ) : (
                <div
                  className="nx-usage-chart-wrap"
                  onMouseLeave={() => setHoveredIdx(null)}
                >
                  <svg
                    className="nx-usage-svg"
                    viewBox={`0 0 ${chartGeom.viewW} ${chartGeom.viewH}`}
                    role="img"
                    aria-label={
                      isEn
                        ? "Dual-axis chart of daily tokens and estimated USD cost"
                        : "每日 Token 吞吐与估算费用双轴趋势图"
                    }
                  >
                    <defs>
                      <linearGradient id="nxCostAreaGrad" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="0%" stopColor="var(--nx-ok)" stopOpacity="0.28" />
                        <stop offset="100%" stopColor="var(--nx-ok)" stopOpacity="0.01" />
                      </linearGradient>
                    </defs>

                    {/* Horizontal Grid Lines + Left (Tokens) & Right (USD) Ticks */}
                    {[0, 0.25, 0.5, 0.75, 1].map((ratio) => {
                      const y = chartGeom.padT + chartGeom.plotH * (1 - ratio);
                      const tokTick = chartGeom.maxTokens * ratio;
                      const usdTick = chartGeom.maxCost * ratio;
                      return (
                        <g key={ratio}>
                          <line
                            x1={chartGeom.padL}
                            y1={y}
                            x2={chartGeom.viewW - chartGeom.padR}
                            y2={y}
                            className="nx-usage-grid-line"
                          />
                          <text
                            x={chartGeom.padL - 8}
                            y={y + 3.5}
                            textAnchor="end"
                            className="nx-usage-axis-label"
                          >
                            {formatTokensCompact(tokTick)}
                          </text>
                          <text
                            x={chartGeom.viewW - chartGeom.padR + 8}
                            y={y + 3.5}
                            textAnchor="start"
                            className="nx-usage-axis-label is-cost"
                          >
                            {formatUsd(usdTick)}
                          </text>
                        </g>
                      );
                    })}

                    {/* Daily Token Bars */}
                    {chartGeom.points.map((p) => {
                      const isHovered = hoveredIdx === p.idx;
                      return (
                        <g key={p.pt.date}>
                          <rect
                            x={p.barX}
                            y={p.barY}
                            width={p.barW}
                            height={Math.max(1, p.barH)}
                            rx={3}
                            className={`nx-usage-token-bar ${isHovered ? "is-hovered" : ""}`}
                          />
                          {p.cachedBarH > 0.5 && (
                            <rect
                              x={p.barX}
                              y={p.cachedBarY}
                              width={p.barW}
                              height={Math.max(1, p.cachedBarH)}
                              rx={2.5}
                              className="nx-usage-cached-bar"
                            />
                          )}
                        </g>
                      );
                    })}

                    {/* Daily Cost Area & Polyline */}
                    {chartGeom.areaPath && (
                      <path d={chartGeom.areaPath} fill="url(#nxCostAreaGrad)" />
                    )}
                    {chartGeom.linePath && (
                      <path
                        d={chartGeom.linePath}
                        fill="none"
                        className="nx-usage-cost-line"
                      />
                    )}

                    {/* Cost Dots + X-Axis Labels + Interactive Hit Zones */}
                    {chartGeom.points.map((p) => {
                      const isHovered = hoveredIdx === p.idx;
                      const showLabel =
                        chartGeom.points.length <= 10 ||
                        p.idx === 0 ||
                        p.idx === chartGeom.points.length - 1 ||
                        p.idx % Math.ceil(chartGeom.points.length / 7) === 0;
                      return (
                        <g key={`pt-${p.pt.date}`}>
                          <circle
                            cx={p.cx}
                            cy={p.costY}
                            r={isHovered ? 4.8 : 3.2}
                            className={`nx-usage-cost-dot ${isHovered ? "is-hovered" : ""}`}
                          />
                          {showLabel && (
                            <text
                              x={p.cx}
                              y={chartGeom.viewH - 8}
                              textAnchor="middle"
                              className="nx-usage-axis-label"
                            >
                              {formatAxisLabel(p.pt.date)}
                            </text>
                          )}
                          <rect
                            x={chartGeom.padL + chartGeom.slotW * p.idx}
                            y={chartGeom.padT}
                            width={chartGeom.slotW}
                            height={chartGeom.plotH}
                            fill="transparent"
                            style={{ cursor: "crosshair" }}
                            onMouseEnter={() => setHoveredIdx(p.idx)}
                            onFocus={() => setHoveredIdx(p.idx)}
                          />
                        </g>
                      );
                    })}
                  </svg>

                  {hoveredPoint && (
                    <div
                      className="nx-usage-tooltip"
                      style={{
                        left: `${Math.min(
                          82,
                          Math.max(18, (hoveredPoint.cx / chartGeom.viewW) * 100)
                        )}%`,
                      }}
                    >
                      <div className="nx-usage-tooltip-date">{hoveredPoint.pt.date}</div>
                      <div className="nx-usage-tooltip-row">
                        <span>{isEn ? "Est. Cost" : "估算费用"}</span>
                        <strong>{formatUsd(hoveredPoint.pt.estimatedCostUsd)}</strong>
                      </div>
                      <div className="nx-usage-tooltip-row">
                        <span>{isEn ? "Input / Output" : "输入 / 输出"}</span>
                        <code>
                          {formatTokensCompact(hoveredPoint.pt.inputTokens)} /{" "}
                          {formatTokensCompact(hoveredPoint.pt.outputTokens)}
                        </code>
                      </div>
                      <div className="nx-usage-tooltip-row">
                        <span>{isEn ? "Cache Hit" : "缓存命中"}</span>
                        <code>
                          {formatTokensCompact(hoveredPoint.pt.cachedTokens)} (
                          {hoveredPoint.hitPct.toFixed(1)}%)
                        </code>
                      </div>
                    </div>
                  )}
                </div>
              )}
            </section>

            {/* 3. Model Distribution Bar */}
            <section className="nx-usage-panel">
              <div className="nx-usage-panel-head">
                <div className="nx-usage-panel-title-group">
                  <Layers size={14} strokeWidth={1.9} aria-hidden="true" />
                  <h3>{isEn ? "Model Token Distribution" : "模型分布对比"}</h3>
                </div>
                <span className="nx-usage-panel-hint">
                  {isEn
                    ? `${modelDistribution.length} models`
                    : `${modelDistribution.length} 个活跃模型`}
                </span>
              </div>

              {modelDistribution.length === 0 ? (
                <p className="nx-console-muted-hint">
                  {isEn ? "No model usage recorded yet." : "暂无模型消耗分布数据。"}
                </p>
              ) : (
                <div className="nx-usage-model-box">
                  <div className="nx-usage-model-bar" role="img" aria-label={isEn ? "Model token share" : "各模型 Token 占比条"}>
                    {modelDistribution.map((m, idx) => {
                      const pct = Math.max(0, m.sharePct ?? 0);
                      if (pct <= 0) return null;
                      return (
                        <span
                          key={m.modelId}
                          className="nx-usage-model-seg"
                          style={{
                            width: `${pct}%`,
                            backgroundColor: MODEL_PALETTE[idx % MODEL_PALETTE.length],
                          }}
                          title={`${m.modelId}: ${formatTokensCompact(m.totalTokens)} (${pct.toFixed(1)}%)`}
                        />
                      );
                    })}
                  </div>

                  <div className="nx-usage-model-legend">
                    {modelDistribution.map((m, idx) => (
                      <div key={m.modelId} className="nx-usage-model-chip">
                        <span
                          className="nx-usage-model-dot"
                          style={{
                            backgroundColor: MODEL_PALETTE[idx % MODEL_PALETTE.length],
                          }}
                          aria-hidden="true"
                        />
                        <code className="nx-usage-model-name">{m.modelId}</code>
                        <span className="nx-usage-model-val">
                          {formatTokensCompact(m.totalTokens)} ({(m.sharePct ?? 0).toFixed(1)}%)
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </section>

            {/* 4. Project Consumption Leaderboard */}
            <section className="nx-usage-panel">
              <div className="nx-usage-panel-head">
                <div className="nx-usage-panel-title-group">
                  <FolderGit2 size={14} strokeWidth={1.9} aria-hidden="true" />
                  <h3>{isEn ? "Project Consumption Leaderboard" : "项目消耗排行榜"}</h3>
                </div>
                <span className="nx-usage-panel-hint">
                  {isEn
                    ? "Sorted by Est. USD Spend · Click a row to switch project"
                    : "按估算费用降序排列 · 点击项目行可直接切换"}
                </span>
              </div>

              {sortedProjects.length === 0 ? (
                <div className="nx-console-empty-state is-compact">
                  <FolderGit2 size={20} strokeWidth={1.6} aria-hidden="true" />
                  <p>
                    {isEn
                      ? "No project token usage recorded for this period."
                      : "当前周期暂无项目消耗记录。"}
                  </p>
                </div>
              ) : (
                <div className="nx-usage-rank-list" role="table" aria-label={isEn ? "Project usage ranking" : "项目消耗排行"}>
                  {sortedProjects.map((proj, index) => {
                    const rank = index + 1;
                    const hitPct =
                      proj.inputTokens > 0 || proj.cachedTokens > 0
                        ? computeStandardCacheHitRatePct(proj.inputTokens, proj.cachedTokens)
                        : Math.max(0, Math.min(100, proj.cacheHitRatePct ?? 0));
                    const rankTone =
                      rank === 1 ? "is-gold" : rank === 2 ? "is-silver" : rank === 3 ? "is-bronze" : "";

                    return (
                      <button
                        key={proj.projectId}
                        type="button"
                        role="row"
                        className="nx-usage-rank-row"
                        disabled={!onSelectProject}
                        onClick={() => onSelectProject?.(proj.projectId)}
                        data-project-id={proj.projectId}
                      >
                        <div className="nx-usage-rank-ident">
                          <span className={`nx-usage-rank-badge ${rankTone}`}>#{rank}</span>
                          <div className="nx-usage-rank-name-col">
                            <div className="nx-usage-rank-name-line">
                              <strong className="nx-usage-rank-name">{proj.projectName}</strong>
                              <span className="nx-usage-session-pill">
                                {isEn
                                  ? `${proj.sessionCount} sessions`
                                  : `${proj.sessionCount} 会话`}
                              </span>
                              {proj.primaryModel && (
                                <code className="nx-usage-primary-model">{proj.primaryModel}</code>
                              )}
                            </div>
                            {proj.rootPath && (
                              <span className="nx-usage-rank-path" title={proj.rootPath}>
                                {proj.rootPath}
                              </span>
                            )}
                          </div>
                        </div>

                        <div className="nx-usage-rank-metrics">
                          <div className="nx-usage-metric-col">
                            <span className="nx-usage-metric-caption">
                              {isEn ? "In / Out / Cached" : "输入 / 输出 / 缓存"}
                            </span>
                            <code className="nx-usage-metric-nums">
                              {formatTokensCompact(proj.inputTokens)} /{" "}
                              {formatTokensCompact(proj.outputTokens)} /{" "}
                              {formatTokensCompact(proj.cachedTokens)}
                            </code>
                          </div>

                          <div className="nx-usage-metric-col is-hit">
                            <span className="nx-usage-metric-caption">
                              {isEn ? "Cache Hit" : "缓存命中率"} ({hitPct.toFixed(1)}%)
                            </span>
                            <div className="nx-usage-hit-bar" aria-hidden="true">
                              <span
                                className="nx-usage-hit-bar-fill"
                                style={{ width: `${hitPct}%` }}
                              />
                            </div>
                          </div>

                          <div className="nx-usage-metric-col is-cost">
                            <strong className="nx-usage-row-cost">
                              {formatUsd(proj.estimatedCostUsd)}
                            </strong>
                            <span className="nx-usage-row-saved">
                              {isEn ? "Saved" : "省"} {formatUsd(proj.cacheSavedUsd)}
                            </span>
                          </div>

                          {onSelectProject && (
                            <span className="nx-usage-row-jump" aria-hidden="true">
                              <ArrowUpRight size={14} strokeWidth={1.9} />
                            </span>
                          )}
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </section>
          </>
        )}
      </div>
    </section>
  );

  if (variant === "page") return surface;

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose?.();
      }}
    >
      {surface}
    </div>
  );
};
