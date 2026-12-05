import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  clampWallpaperConfig,
  resolveEffectiveAnimation,
  resolveThemeAwareGradient,
  resolveThemeAwareSolid,
  validateWallpaperMediaUrl,
  type CanvasShaderPreset,
  type GpuBudgetLevel,
  type SceneWallpaperConfig,
  type WallpaperScene,
} from "../lib/wallpaperEngine";

export interface WallpaperLayerProps {
  scene: WallpaperScene;
  config: SceneWallpaperConfig;
  resolvedTheme: "dark" | "light";
  material: "liquid-glass" | "neural-console";
  reduceMotion: boolean;
  gpuBudget: GpuBudgetLevel;
  className?: string;
}

interface StarParticle {
  x: number;
  y: number;
  r: number;
  speed: number;
  phase: number;
  hue: number;
}

interface PrismOrb {
  bx: number;
  by: number;
  rx: number;
  ry: number;
  radius: number;
  speed: number;
  phase: number;
  colorDark: string;
  colorLight: string;
}

const PRISM_ORBS: ReadonlyArray<PrismOrb> = [
  {
    bx: 0.24,
    by: 0.28,
    rx: 0.1,
    ry: 0.08,
    radius: 0.42,
    speed: 0.26,
    phase: 0.4,
    colorDark: "rgba(59, 130, 246, 0.34)",
    colorLight: "rgba(59, 130, 246, 0.2)",
  },
  {
    bx: 0.76,
    by: 0.32,
    rx: 0.09,
    ry: 0.1,
    radius: 0.4,
    speed: 0.21,
    phase: 2.1,
    colorDark: "rgba(168, 85, 247, 0.3)",
    colorLight: "rgba(139, 92, 246, 0.17)",
  },
  {
    bx: 0.52,
    by: 0.78,
    rx: 0.12,
    ry: 0.07,
    radius: 0.38,
    speed: 0.18,
    phase: 4.0,
    colorDark: "rgba(20, 184, 166, 0.24)",
    colorLight: "rgba(16, 185, 129, 0.16)",
  },
];

function createDeterministicStars(count: number): StarParticle[] {
  const stars: StarParticle[] = [];
  let seed = 133791;
  const nextRand = () => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return seed / 0xffffffff;
  };
  for (let i = 0; i < count; i += 1) {
    stars.push({
      x: nextRand(),
      y: nextRand(),
      r: 0.65 + nextRand() * 1.45,
      speed: 0.004 + nextRand() * 0.012,
      phase: nextRand() * Math.PI * 2,
      hue: 195 + Math.round(nextRand() * 65),
    });
  }
  return stars;
}

function drawCanvasShaderFrame(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  preset: CanvasShaderPreset,
  theme: "dark" | "light",
  timeSec: number,
  pointer: { x: number; y: number },
  stars: StarParticle[]
): void {
  const isLight = theme === "light";
  ctx.clearRect(0, 0, width, height);

  // Subtle base coat matched to theme
  const bgGrad = ctx.createLinearGradient(0, 0, width, height);
  if (isLight) {
    bgGrad.addColorStop(0, "#f5f8fd");
    bgGrad.addColorStop(0.5, "#eef3fb");
    bgGrad.addColorStop(1, "#f4f7fc");
  } else {
    bgGrad.addColorStop(0, "#090d16");
    bgGrad.addColorStop(0.5, "#0f1524");
    bgGrad.addColorStop(1, "#0a0e18");
  }
  ctx.fillStyle = bgGrad;
  ctx.fillRect(0, 0, width, height);

  const minDim = Math.max(240, Math.min(width, height));

  if (preset === "aurora_mesh") {
    const ribbons = isLight
      ? [
          { color: "rgba(56, 189, 248, 0.24)", y: 0.24, amp: 0.08, freq: 1.4, phase: 0 },
          { color: "rgba(99, 102, 241, 0.2)", y: 0.48, amp: 0.09, freq: 1.1, phase: 1.7 },
          { color: "rgba(16, 185, 129, 0.16)", y: 0.72, amp: 0.07, freq: 1.6, phase: 3.1 },
        ]
      : [
          { color: "rgba(56, 189, 248, 0.28)", y: 0.25, amp: 0.09, freq: 1.4, phase: 0 },
          { color: "rgba(99, 102, 241, 0.26)", y: 0.5, amp: 0.1, freq: 1.1, phase: 1.7 },
          { color: "rgba(20, 184, 166, 0.2)", y: 0.76, amp: 0.08, freq: 1.5, phase: 3.2 },
        ];

    for (const r of ribbons) {
      const cx = width * (0.5 + 0.18 * Math.sin(timeSec * 0.25 + r.phase));
      const cy = height * (r.y + r.amp * Math.cos(timeSec * 0.3 + r.phase));
      const rad = minDim * 0.68;
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, rad);
      g.addColorStop(0, r.color);
      g.addColorStop(1, "rgba(0,0,0,0)");
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, width, height);
    }

    // Flowing silk wave line accent
    ctx.save();
    ctx.lineWidth = 1.25;
    for (let band = 0; band < 3; band += 1) {
      ctx.beginPath();
      const baseY = height * (0.28 + band * 0.22);
      for (let x = 0; x <= width; x += Math.max(18, Math.floor(width / 36))) {
        const nx = x / Math.max(1, width);
        const y =
          baseY +
          Math.sin(nx * Math.PI * 2.2 + timeSec * 0.45 + band * 1.4) * (height * 0.055) +
          Math.cos(nx * Math.PI * 3.6 - timeSec * 0.3 + band) * (height * 0.02);
        if (x === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = isLight
        ? `rgba(59, 130, 246, ${0.12 - band * 0.02})`
        : `rgba(125, 211, 252, ${0.14 - band * 0.025})`;
      ctx.stroke();
    }
    ctx.restore();
    return;
  }

  if (preset === "liquid_prism") {
    for (const orb of PRISM_ORBS) {
      const x =
        width *
        (orb.bx +
          Math.sin(timeSec * orb.speed + orb.phase) * orb.rx +
          (pointer.x - 0.5) * 0.04);
      const y =
        height *
        (orb.by +
          Math.cos(timeSec * orb.speed * 0.85 + orb.phase) * orb.ry +
          (pointer.y - 0.5) * 0.04);
      const radius = minDim * orb.radius;
      const g = ctx.createRadialGradient(x, y, radius * 0.06, x, y, radius);
      g.addColorStop(0, isLight ? orb.colorLight : orb.colorDark);
      g.addColorStop(0.55, isLight ? "rgba(147, 197, 253, 0.07)" : "rgba(99, 102, 241, 0.09)");
      g.addColorStop(1, "rgba(0,0,0,0)");
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, width, height);
    }

    // Diagonal glass specular sweep
    const sweepPos = ((timeSec * 0.08) % 1.6) - 0.3;
    const sweepX = width * sweepPos;
    const sheen = ctx.createLinearGradient(sweepX - 180, 0, sweepX + 180, height);
    sheen.addColorStop(0, "rgba(255,255,255,0)");
    sheen.addColorStop(0.5, isLight ? "rgba(255,255,255,0.22)" : "rgba(255,255,255,0.06)");
    sheen.addColorStop(1, "rgba(255,255,255,0)");
    ctx.fillStyle = sheen;
    ctx.fillRect(0, 0, width, height);
    return;
  }

  if (preset === "neural_grid") {
    const cols = Math.max(7, Math.min(16, Math.round(width / 105)));
    const rows = Math.max(5, Math.min(11, Math.round(height / 95)));
    const px = (pointer.x - 0.5) * 18;
    const py = (pointer.y - 0.5) * 14;
    const nodes: Array<{ x: number; y: number }> = [];

    for (let r = 0; r <= rows; r += 1) {
      for (let c = 0; c <= cols; c += 1) {
        const baseX = (c / cols) * width;
        const baseY = (r / rows) * height;
        const waveX = Math.sin(timeSec * 0.55 + r * 0.7 + c * 0.4) * 7 + px * ((r % 3) * 0.25);
        const waveY = Math.cos(timeSec * 0.48 + c * 0.65 + r * 0.35) * 7 + py * ((c % 3) * 0.25);
        nodes.push({ x: baseX + waveX, y: baseY + waveY });
      }
    }

    const stride = cols + 1;
    ctx.lineWidth = 0.85;
    ctx.strokeStyle = isLight ? "rgba(14, 116, 144, 0.12)" : "rgba(56, 189, 248, 0.14)";
    ctx.beginPath();
    for (let r = 0; r <= rows; r += 1) {
      for (let c = 0; c <= cols; c += 1) {
        const idx = r * stride + c;
        const n = nodes[idx];
        if (c < cols) {
          const right = nodes[idx + 1];
          ctx.moveTo(n.x, n.y);
          ctx.lineTo(right.x, right.y);
        }
        if (r < rows) {
          const down = nodes[idx + stride];
          ctx.moveTo(n.x, n.y);
          ctx.lineTo(down.x, down.y);
        }
      }
    }
    ctx.stroke();

    for (let i = 0; i < nodes.length; i += 1) {
      const n = nodes[i];
      const pulse = 0.45 + 0.55 * Math.sin(timeSec * 1.1 + i * 0.5);
      ctx.fillStyle = isLight
        ? `rgba(2, 132, 199, ${0.14 + pulse * 0.16})`
        : `rgba(125, 211, 252, ${0.16 + pulse * 0.24})`;
      ctx.beginPath();
      ctx.arc(n.x, n.y, 1.5 + pulse * 0.9, 0, Math.PI * 2);
      ctx.fill();
    }
    return;
  }

  // starfield_drift
  const nebula = ctx.createRadialGradient(
    width * 0.32,
    height * 0.28,
    0,
    width * 0.32,
    height * 0.28,
    minDim * 0.65
  );
  nebula.addColorStop(0, isLight ? "rgba(99, 102, 241, 0.15)" : "rgba(79, 70, 229, 0.22)");
  nebula.addColorStop(1, "rgba(0,0,0,0)");
  ctx.fillStyle = nebula;
  ctx.fillRect(0, 0, width, height);

  for (const s of stars) {
    const x = ((s.x + timeSec * s.speed * 0.45 + (pointer.x - 0.5) * 0.015) % 1 + 1) % 1;
    const y = ((s.y - timeSec * s.speed * 0.2 + (pointer.y - 0.5) * 0.015) % 1 + 1) % 1;
    const twinkle = 0.45 + 0.55 * Math.sin(timeSec * 1.3 + s.phase);
    ctx.fillStyle = isLight
      ? `hsla(${s.hue}, 70%, 42%, ${0.16 + twinkle * 0.2})`
      : `hsla(${s.hue}, 82%, 82%, ${0.24 + twinkle * 0.48})`;
    ctx.beginPath();
    ctx.arc(x * width, y * height, s.r, 0, Math.PI * 2);
    ctx.fill();
  }
}

export const WallpaperLayer: React.FC<WallpaperLayerProps> = ({
  scene,
  config,
  resolvedTheme,
  material,
  reduceMotion,
  gpuBudget,
  className = "",
}) => {
  const safeConfig = useMemo(() => clampWallpaperConfig(config), [config]);
  const [isDocumentHidden, setIsDocumentHidden] = useState<boolean>(() =>
    typeof document !== "undefined" ? Boolean(document.hidden) : false
  );
  const [osReduceMotion, setOsReduceMotion] = useState<boolean>(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
    try {
      return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    } catch {
      return false;
    }
  });
  const [mediaFailed, setMediaFailed] = useState(false);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const pointerRef = useRef<{ x: number; y: number }>({ x: 0.5, y: 0.5 });
  const starsRef = useRef<StarParticle[] | null>(null);

  useEffect(() => {
    setMediaFailed(false);
  }, [safeConfig.mediaUrl, safeConfig.mode]);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onVisChange = () => setIsDocumentHidden(Boolean(document.hidden));
    document.addEventListener("visibilitychange", onVisChange);
    return () => document.removeEventListener("visibilitychange", onVisChange);
  }, []);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const mql = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onChange = (e: MediaQueryListEvent) => setOsReduceMotion(e.matches);
    setOsReduceMotion(mql.matches);
    mql.addEventListener?.("change", onChange);
    return () => mql.removeEventListener?.("change", onChange);
  }, []);

  const effectiveReduceMotion = reduceMotion || osReduceMotion;
  const animState = useMemo(
    () =>
      resolveEffectiveAnimation(
        safeConfig,
        effectiveReduceMotion,
        gpuBudget,
        isDocumentHidden
      ),
    [safeConfig, effectiveReduceMotion, gpuBudget, isDocumentHidden]
  );

  const mediaValidation = useMemo(
    () => validateWallpaperMediaUrl(safeConfig.mediaUrl),
    [safeConfig.mediaUrl]
  );

  const fallbackGradient = useMemo(
    () => resolveThemeAwareGradient(safeConfig, resolvedTheme),
    [safeConfig, resolvedTheme]
  );

  const resolvedSolid = useMemo(
    () => resolveThemeAwareSolid(safeConfig, resolvedTheme),
    [safeConfig, resolvedTheme]
  );

  // Strict GPU protection for <video>: auto-pause on reduceMotion, low GPU, hidden doc, or animate=false
  useEffect(() => {
    if (safeConfig.mode !== "video") return;
    const videoEl = videoRef.current;
    if (!videoEl) return;
    if (!animState.shouldAnimate) {
      try {
        videoEl.pause();
      } catch {
        // jsdom does not implement HTMLMediaElement.pause
      }
      return;
    }
    try {
      const playPromise = videoEl.play?.();
      if (playPromise && typeof playPromise.catch === "function") {
        playPromise.catch(() => {});
      }
    } catch {
      // Ignore autoplay blocks in test environments
    }
  }, [safeConfig.mode, animState.shouldAnimate, mediaValidation.normalizedUrl]);

  // Passive pointer tracking for subtle parallax on interactive Canvas shaders
  useEffect(() => {
    if (safeConfig.mode !== "canvas" || !animState.shouldAnimate) return;
    if (typeof window === "undefined") return;
    const onPointerMove = (event: PointerEvent) => {
      const w = Math.max(1, window.innerWidth);
      const h = Math.max(1, window.innerHeight);
      pointerRef.current = {
        x: Math.min(1, Math.max(0, event.clientX / w)),
        y: Math.min(1, Math.max(0, event.clientY / h)),
      };
    };
    window.addEventListener("pointermove", onPointerMove, { passive: true });
    return () => window.removeEventListener("pointermove", onPointerMove);
  }, [safeConfig.mode, animState.shouldAnimate]);

  // Canvas2D real-time shader renderer with strict FPS cap & static single-frame fallback
  useEffect(() => {
    if (safeConfig.mode !== "canvas") return;
    const canvas = canvasRef.current;
    if (!canvas) return;

    let ctx: CanvasRenderingContext2D | null = null;
    try {
      ctx = canvas.getContext("2d");
    } catch {
      ctx = null;
    }
    // jsdom lacks 2D canvas context by default — gracefully degrade without errors
    if (!ctx) return;

    if (!starsRef.current) {
      starsRef.current = createDeterministicStars(gpuBudget === "high" ? 72 : 44);
    }

    const dpr = Math.min(
      typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1,
      gpuBudget === "high" ? 2 : 1.5
    );

    const resize = () => {
      const rect = canvas.getBoundingClientRect();
      const w = Math.max(160, Math.round(rect.width || 640));
      const h = Math.max(120, Math.round(rect.height || 360));
      const targetW = Math.round(w * dpr);
      const targetH = Math.round(h * dpr);
      if (canvas.width !== targetW || canvas.height !== targetH) {
        canvas.width = targetW;
        canvas.height = targetH;
      }
      ctx!.setTransform(dpr, 0, 0, dpr, 0, 0);
      return { w, h };
    };

    let dims = resize();
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(() => {
        dims = resize();
        if (!animState.shouldAnimate) {
          drawCanvasShaderFrame(
            ctx!,
            dims.w,
            dims.h,
            safeConfig.canvasPreset,
            resolvedTheme,
            0.4,
            pointerRef.current,
            starsRef.current!
          );
        }
      });
      ro.observe(canvas);
    }

    // Always paint an immediate initial frame (static frame when paused / low GPU / reduceMotion)
    drawCanvasShaderFrame(
      ctx,
      dims.w,
      dims.h,
      safeConfig.canvasPreset,
      resolvedTheme,
      0.4,
      pointerRef.current,
      starsRef.current
    );

    if (!animState.shouldAnimate || animState.effectiveFps <= 0) {
      return () => {
        ro?.disconnect();
      };
    }

    const minFrameMs = 1000 / Math.max(1, animState.effectiveFps);
    let rafId = 0;
    let lastDrawMs = 0;
    const startMs = typeof performance !== "undefined" ? performance.now() : Date.now();

    const tick = (nowMs: number) => {
      rafId = window.requestAnimationFrame(tick);
      if (nowMs - lastDrawMs < minFrameMs) return;
      lastDrawMs = nowMs;
      const elapsedSec = (nowMs - startMs) / 1000;
      drawCanvasShaderFrame(
        ctx!,
        dims.w,
        dims.h,
        safeConfig.canvasPreset,
        resolvedTheme,
        elapsedSec,
        pointerRef.current,
        starsRef.current!
      );
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      window.cancelAnimationFrame(rafId);
      ro?.disconnect();
    };
  }, [
    safeConfig.mode,
    safeConfig.canvasPreset,
    resolvedTheme,
    gpuBudget,
    animState.shouldAnimate,
    animState.effectiveFps,
  ]);

  const isVideoPaused = safeConfig.mode === "video" && !animState.shouldAnimate;

  // Mode `none`: transparent lightweight sentinel without extra child media/canvas/scrim nodes
  if (safeConfig.mode === "none") {
    return (
      <div
        className={`nx-wallpaper-layer is-mode-none ${className}`.trim()}
        aria-hidden="true"
        data-wallpaper-scene={scene}
        data-wallpaper-mode="none"
        data-wallpaper-animated="false"
        data-gpu-budget={gpuBudget}
      />
    );
  }

  const blurStyle: React.CSSProperties =
    safeConfig.blurPx > 0
      ? {
          filter: `blur(${safeConfig.blurPx}px)`,
          transform: "scale(1.06)",
        }
      : {};

  const scrimColor =
    resolvedTheme === "light"
      ? `rgba(248, 250, 253, ${safeConfig.scrimOpacity})`
      : `rgba(8, 10, 16, ${safeConfig.scrimOpacity})`;

  const useValidMedia =
    (safeConfig.mode === "image" || safeConfig.mode === "video") &&
    mediaValidation.valid &&
    !mediaFailed;

  return (
    <div
      className={`nx-wallpaper-layer is-mode-${safeConfig.mode} is-theme-${resolvedTheme} is-material-${material} ${
        animState.shouldAnimate ? "is-animated" : "is-static"
      } ${className}`.trim()}
      aria-hidden="true"
      data-wallpaper-scene={scene}
      data-wallpaper-mode={safeConfig.mode}
      data-wallpaper-animated={String(animState.shouldAnimate)}
      data-gpu-budget={gpuBudget}
      data-wallpaper-paused={isVideoPaused ? "true" : undefined}
      data-wallpaper-pause-reason={
        animState.pausedReason !== "none" ? animState.pausedReason : undefined
      }
    >
      {/* Solid Layer */}
      {safeConfig.mode === "solid" && (
        <div
          className="nx-wallpaper-surface is-solid"
          style={{
            backgroundColor: resolvedSolid,
            opacity: safeConfig.opacity,
          }}
        />
      )}

      {/* Multi-Stop Gradient Layer */}
      {safeConfig.mode === "gradient" && (
        <div
          className={`nx-wallpaper-surface is-gradient ${
            animState.shouldAnimate ? "is-breathing" : ""
          }`}
          style={{
            backgroundImage: fallbackGradient,
            opacity: safeConfig.opacity,
            ...blurStyle,
          }}
        />
      )}

      {/* High-Res Image Layer (auto-fallback to curated gradient on invalid/failed URL) */}
      {safeConfig.mode === "image" &&
        (useValidMedia ? (
          <img
            className="nx-wallpaper-media"
            src={mediaValidation.normalizedUrl}
            alt=""
            decoding="async"
            loading="eager"
            onError={() => setMediaFailed(true)}
            style={{
              opacity: safeConfig.opacity,
              ...blurStyle,
            }}
          />
        ) : (
          <div
            className="nx-wallpaper-surface is-gradient is-fallback"
            style={{
              backgroundImage: fallbackGradient,
              opacity: safeConfig.opacity,
              ...blurStyle,
            }}
          />
        ))}

      {/* Muted Looping Video Layer with strict GPU/Visibility/ReduceMotion freeze */}
      {safeConfig.mode === "video" &&
        (useValidMedia ? (
          <video
            ref={videoRef}
            className="nx-wallpaper-media"
            src={mediaValidation.normalizedUrl}
            autoPlay={animState.shouldAnimate}
            loop
            muted
            playsInline
            preload="metadata"
            onError={() => setMediaFailed(true)}
            style={{
              opacity: safeConfig.opacity,
              ...blurStyle,
            }}
          />
        ) : (
          <div
            className="nx-wallpaper-surface is-gradient is-fallback"
            style={{
              backgroundImage: fallbackGradient,
              opacity: safeConfig.opacity,
              ...blurStyle,
            }}
          />
        ))}

      {/* Real-time Interactive Canvas2D Shader Layer (with CSS gradient base for zero flash / jsdom fallback) */}
      {safeConfig.mode === "canvas" && (
        <>
          <div
            className="nx-wallpaper-surface is-gradient is-canvas-underlay"
            style={{
              backgroundImage: fallbackGradient,
              opacity: safeConfig.opacity,
            }}
          />
          <canvas
            ref={canvasRef}
            className="nx-wallpaper-canvas"
            data-canvas-preset={safeConfig.canvasPreset}
            style={{
              opacity: safeConfig.opacity,
              ...blurStyle,
            }}
          />
        </>
      )}

      {/* Theme-aware Contrast Scrim for WCAG text legibility */}
      {safeConfig.scrimOpacity > 0 && (
        <div
          className="nx-wallpaper-scrim"
          style={{
            backgroundColor: scrimColor,
          }}
        />
      )}
    </div>
  );
};
