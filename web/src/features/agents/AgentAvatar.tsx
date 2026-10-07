import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";
import type { AnimationItem } from "lottie-web";
import { MascotAvatar } from "../chat/MascotAvatar";
import { agentsApi, agentKeys } from "./api";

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
  size = 44,
  working = false,
}: {
  id: string;
  size?: number;
  working?: boolean;
}) {
  const avatar = useQuery({
    queryKey: agentKeys.avatar(id),
    queryFn: ({ signal }) => agentsApi.avatar(id, signal),
    staleTime: Infinity,
    retry: 1,
  });
  return avatar.data ? (
    <LottieAvatar
      key={`${id}:${avatar.dataUpdatedAt}`}
      data={avatar.data}
      size={size}
      working={working}
    />
  ) : (
    <Fallback size={size} />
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
function LottieAvatar({
  data,
  size,
  working,
}: {
  data: Record<string, unknown>;
  size: number;
  working: boolean;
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
    if (working && size >= 36 && !reduceMotion && visible && inView)
      player.current?.play();
    else player.current?.goToAndStop(0, true);
  }, [ready, working, size, reduceMotion, visible, inView]);
  return (
    <span
      aria-hidden="true"
      className="relative block shrink-0 rounded-xl bg-muted"
      style={{ width: size, height: size }}
    >
      {!ready && <Fallback size={size} />}
      <span
        ref={container}
        data-agent-avatar="lottie"
        data-playing={
          ready && working && size >= 36 && !reduceMotion && visible && inView
        }
        className="absolute inset-[6%] block"
        style={{ opacity: ready ? 1 : 0 }}
      />
    </span>
  );
}
