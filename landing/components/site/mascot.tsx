"use client";

import { motion, useMotionValue, useSpring, useTransform } from "motion/react";
import Image from "next/image";
import { useReducedMotion } from "./use-media";

type Props = {
  size: number;
  hop: number;
  label: string;
  expanded: boolean;
  onClick: () => void;
  className?: string;
};

/** Pocket Rex: floats, tilts toward the pointer and hops whenever `hop` changes. */
export function Mascot({ size, hop, label, expanded, onClick, className }: Props) {
  const reduced = useReducedMotion();
  const px = useMotionValue(0);
  const py = useMotionValue(0);
  const rotateY = useSpring(useTransform(px, [-0.5, 0.5], [-16, 16]), { stiffness: 160, damping: 18 });
  const rotateX = useSpring(useTransform(py, [-0.5, 0.5], [12, -12]), { stiffness: 160, damping: 18 });

  return (
    <motion.button
      type="button"
      aria-label={label}
      aria-expanded={expanded}
      className={`relative shrink-0 cursor-pointer [perspective:900px] ${className ?? ""}`}
      style={{ width: size, height: size }}
      onPointerMove={(e) => {
        if (reduced) return;
        const r = e.currentTarget.getBoundingClientRect();
        px.set((e.clientX - r.left) / r.width - 0.5);
        py.set((e.clientY - r.top) / r.height - 0.5);
      }}
      onPointerLeave={() => {
        px.set(0);
        py.set(0);
      }}
      onClick={onClick}
    >
      <motion.div
        className="absolute inset-x-[18%] bottom-[1%] h-[7%] rounded-[50%] bg-accent/30 blur-md"
        animate={reduced ? { scaleX: 1, opacity: 0.9 } : { scaleX: [1, 0.82, 1], opacity: [0.9, 0.55, 0.9] }}
        transition={{ duration: 4, repeat: Infinity, ease: "easeInOut" }}
      />
      <motion.div
        className="h-full w-full"
        animate={reduced ? { y: 0 } : { y: [0, -size * 0.06, 0] }}
        transition={{ duration: 4, repeat: Infinity, ease: "easeInOut" }}
      >
        <motion.div
          key={hop}
          className="h-full w-full [transform-style:preserve-3d]"
          style={{ rotateX, rotateY }}
          initial={hop === 0 || reduced ? false : { y: 0, scale: 1 }}
          animate={
            hop === 0 || reduced
              ? undefined
              : { y: [0, -size * 0.26, 0, -size * 0.07, 0], scale: [1, 1.05, 0.96, 1.01, 1] }
          }
          transition={{ duration: 0.8, ease: "easeOut" }}
        >
          <Image
            src="/mascot.png"
            alt=""
            width={1024}
            height={1024}
            sizes={`${size}px`}
            className="h-full w-full select-none object-contain drop-shadow-[0_14px_24px_rgb(94_96_232/0.3)]"
            draggable={false}
          />
        </motion.div>
      </motion.div>
    </motion.button>
  );
}
