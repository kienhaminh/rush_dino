import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { AnimationItem } from "lottie-web";
import { MascotAvatar } from "@/components/conversation/MascotAvatar";
import type { AgentMood } from "./api";
import type { BotAvatarSpec } from "./botAvatarData";
import { BotAvatar } from "./BotAvatar";

const reducedMotion = () =>
  window.matchMedia("(prefers-reduced-motion: reduce)").matches;
const subscribeMotion = (notify: () => void) => {
  const media = window.matchMedia("(prefers-reduced-motion: reduce)");
  media.addEventListener("change", notify);
  return () => media.removeEventListener("change", notify);
};
const subscribeVisibility = (notify: () => void) => {
  document.addEventListener("visibilitychange", notify);
  return () => document.removeEventListener("visibilitychange", notify);
};

export function AgentAvatar({
  id,
  avatar,
  mood,
  pendingApprovalCount,
  lastCompletedAt,
  size = 44,
}: {
  id: string;
  name?: string;
  avatar?: BotAvatarSpec | null;
  mood?: AgentMood;
  pendingApprovalCount?: number;
  lastCompletedAt?: string | null;
  size?: number;
}) {
  if (id === "main") {
    return <MascotAvatar size={size} />;
  }
  return (
    <BotAvatar
      id={id}
      avatar={avatar}
      mood={mood}
      pendingApprovalCount={pendingApprovalCount}
      lastCompletedAt={lastCompletedAt}
      size={size}
    />
  );
}
function Fallback({ size }: { size: number }) {
  return (
    <span
      aria-hidden="true"
      className="grid shrink-0 place-items-center rounded-xl bg-muted"
      style={{ width: size, height: size }}
    >
      <MascotAvatar size={size * 0.88} />
    </span>
  );
}
export function LottieAvatar({
  data,
  size,
  framed = true,
}: {
  data: Record<string, unknown>;
  size: number;
  framed?: boolean;
}) {
  const container = useRef<HTMLSpanElement>(null);
  const player = useRef<AnimationItem | null>(null);
  const [ready, setReady] = useState(false);
  const [inView, setInView] = useState(true);
  const reduceMotion = useSyncExternalStore(subscribeMotion, reducedMotion);
  const visible = useSyncExternalStore(
    subscribeVisibility,
    () => document.visibilityState === "visible",
  );
  useEffect(() => {
    const target = container.current;
    if (!target) return;
    let disposed = false;
    let animation: AnimationItem | undefined;
    const observer = new IntersectionObserver(([entry]) =>
      setInView(entry?.isIntersecting ?? false),
    );
    observer.observe(target);
    void import("lottie-web/build/player/lottie_light")
      .then(({ default: lottie }) => {
        if (disposed) return;
        animation = lottie.loadAnimation({
          container: target,
          renderer: "svg",
          animationData: structuredClone(data),
          loop: true,
          autoplay: false,
        });
        player.current = animation;
        animation.addEventListener("DOMLoaded", () => {
          if (!disposed) setReady(true);
        });
        animation.addEventListener("data_failed", () => {
          if (!disposed) setReady(false);
        });
      })
      .catch(() => {
        if (!disposed) setReady(false);
      });
    return () => {
      disposed = true;
      observer.disconnect();
      animation?.destroy();
      player.current = null;
    };
  }, [data]);
  useEffect(() => {
    if (!ready) return;
    if (size >= 36 && !reduceMotion && visible && inView)
      player.current?.play();
    else player.current?.pause();
  }, [ready, size, reduceMotion, visible, inView]);
  return (
    <span
      aria-hidden="true"
      className={
        framed
          ? "relative block shrink-0 rounded-xl bg-muted"
          : "relative block shrink-0"
      }
      style={{ width: size, height: size }}
    >
      {!ready &&
        (framed ? <Fallback size={size} /> : <MascotAvatar size={size} />)}
      <span
        ref={container}
        data-agent-avatar="lottie"
        data-playing={ready && size >= 36 && !reduceMotion && visible && inView}
        className={
          framed ? "absolute inset-[6%] block" : "absolute inset-0 block"
        }
        style={{ opacity: ready ? 1 : 0 }}
      />
    </span>
  );
}
