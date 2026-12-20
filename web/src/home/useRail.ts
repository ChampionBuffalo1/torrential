import { type RefCallback, useCallback, useLayoutEffect, useRef, useState } from "react";

export interface RailMetrics {
  over: boolean;
  atStart: boolean;
  atEnd: boolean;
}

/** Whether a rail overflows and sits at either end, with a 2 px tolerance for subpixel scroll positions. */
export function railMetrics(scrollLeft: number, clientWidth: number, scrollWidth: number): RailMetrics {
  const max = Math.max(0, scrollWidth - clientWidth);
  return {
    over: scrollWidth - clientWidth > 2,
    atStart: scrollLeft <= 2,
    atEnd: scrollLeft >= max - 2,
  };
}

/** One button press's scroll distance: 85% of the rail, and never a step so small it feels stuck. */
export function railStep(clientWidth: number): number {
  return Math.max(240, clientWidth * 0.85);
}

export function railScrollBehavior(reducedMotion: boolean): ScrollBehavior {
  return reducedMotion ? "auto" : "smooth";
}

function sameMetrics(a: RailMetrics, b: RailMetrics): boolean {
  return a.over === b.over && a.atStart === b.atStart && a.atEnd === b.atEnd;
}

/**
 * A single-row horizontal rail's overflow state, start/end position, and scroll buttons.
 * Attach the returned `ref` to the scrolling element.
 */
export function useRail<T extends HTMLElement>() {
  const element = useRef<T | null>(null);
  const [node, setNode] = useState<T | null>(null);
  const [metrics, setMetrics] = useState<RailMetrics>({ over: false, atStart: true, atEnd: true });

  const sync = useCallback(() => {
    const rail = element.current;
    if (!rail) return;
    const next = railMetrics(rail.scrollLeft, rail.clientWidth, rail.scrollWidth);
    setMetrics((before) => (sameMetrics(before, next) ? before : next));
  }, []);

  const ref = useCallback<RefCallback<T>>((value) => {
    element.current = value;
    setNode(value);
  }, []);

  // Also measures after every render, so cards that arrive or change width update the buttons.
  useLayoutEffect(() => {
    sync();
  });

  useLayoutEffect(() => {
    if (!node) return;
    node.addEventListener("scroll", sync, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(sync);
    observer?.observe(node);
    addEventListener("resize", sync);
    return () => {
      node.removeEventListener("scroll", sync);
      observer?.disconnect();
      removeEventListener("resize", sync);
    };
  }, [node, sync]);

  const scroll = useCallback((direction: -1 | 1) => {
    const rail = element.current;
    if (!rail) return;
    const reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    rail.scrollBy({
      left: direction * railStep(rail.clientWidth),
      behavior: railScrollBehavior(reduced),
    });
  }, []);

  const prev = useCallback(() => scroll(-1), [scroll]);
  const next = useCallback(() => scroll(1), [scroll]);
  return { ref, over: metrics.over, atStart: metrics.atStart, atEnd: metrics.atEnd, prev, next };
}
