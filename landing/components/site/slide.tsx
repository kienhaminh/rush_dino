"use client";

import { motion, useScroll, useTransform } from "motion/react";
import { useReducedMotion } from "./use-media";
import { useRef, type ReactNode } from "react";
import { useActiveSlide } from "./story-store";

export const EASE = [0.22, 1, 0.36, 1] as const;

type SlideProps = {
  id: string;
  label: string;
  className?: string;
  children: ReactNode;
};

/** One full-screen scene. Children receive "on"/"off" variants as the slide becomes current. */
export function Slide({ id, label, className, children }: SlideProps) {
  const ref = useRef<HTMLElement>(null);
  const active = useActiveSlide() === id;
  const reduced = useReducedMotion();
  const enter = useScroll({ target: ref, offset: ["start end", "start start"] }).scrollYProgress;
  const leave = useScroll({ target: ref, offset: ["end end", "end start"] }).scrollYProgress;
  const depth = useTransform([enter, leave], ([a, b]: number[]) => (a < 1 ? a - 1 : b));
  const opacity = useTransform(depth, [-1, -0.35, 0, 0.35, 1], [0, 1, 1, 1, 0]);

  return (
    <section ref={ref} id={id} data-slide aria-label={label} className="relative flex min-h-svh snap-start snap-always overflow-x-clip">
      <motion.div
        className="flex w-full flex-col justify-center px-5 pt-[72px] pb-24 sm:px-8 sm:pb-[104px] md:pt-24 xl:pb-20 short:pt-[72px] xl:short:pb-10"
        style={reduced ? { opacity: 1 } : { opacity }}
        initial={false}
        animate={active ? "on" : "off"}
      >
        <div className={`mx-auto w-full max-w-[1180px] ${className ?? ""}`}>{children}</div>
      </motion.div>
    </section>
  );
}

export function SlideHeader({ title, children, className }: { title: ReactNode; children?: ReactNode; className?: string }) {
  return (
    <div className={`max-w-[640px] ${className ?? ""}`}>
      <h2 className="headline text-fg">{title}</h2>
      {children && <p className="mt-4 max-w-[34rem] text-base leading-relaxed text-fg-muted sm:text-[17px] short:mt-3">{children}</p>}
    </div>
  );
}
