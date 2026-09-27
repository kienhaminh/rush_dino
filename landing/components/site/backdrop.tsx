"use client";

import { motion } from "motion/react";
import { slideIndex } from "./slides";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

const SPOTS: [number, number, number, number][] = [
  [72, 18, 18, 78],
  [22, 30, 80, 70],
  [78, 58, 24, 22],
  [26, 64, 70, 30],
  [28, 70, 76, 26],
  [70, 32, 20, 72],
  [24, 24, 74, 68],
  [74, 60, 30, 20],
  [30, 38, 72, 74],
  [66, 26, 22, 70],
  [50, 40, 50, 80],
];

/** Faint dot grid plus two soft glows that drift to a new spot on every slide. */
export function Backdrop() {
  const index = slideIndex(useActiveSlide());
  const reduced = useReducedMotion();
  const [ax, ay, bx, by] = SPOTS[index % SPOTS.length];
  const move = reduced ? { duration: 0 } : { type: "spring" as const, stiffness: 30, damping: 18 };

  return (
    <div aria-hidden className="pointer-events-none fixed inset-0 z-0 overflow-hidden">
      <div className="absolute inset-0 opacity-70 [background-image:radial-gradient(var(--line-strong)_1px,transparent_1.2px)] [background-size:28px_28px] [mask-image:radial-gradient(ellipse_75%_65%_at_50%_45%,black_20%,transparent_100%)]" />
      <motion.div
        className="absolute top-0 left-0 -mt-[32vmax] -ml-[32vmax] size-[64vmax] rounded-full"
        style={{ background: "radial-gradient(closest-side, var(--glow), transparent)" }}
        initial={false}
        animate={{ x: `${ax}vw`, y: `${ay}vh` }}
        transition={move}
      />
      <motion.div
        className="absolute top-0 left-0 -mt-[26vmax] -ml-[26vmax] size-[52vmax] rounded-full opacity-70"
        style={{ background: "radial-gradient(closest-side, color-mix(in srgb, var(--teal) 16%, transparent), transparent)" }}
        initial={false}
        animate={{ x: `${bx}vw`, y: `${by}vh` }}
        transition={move}
      />
    </div>
  );
}
