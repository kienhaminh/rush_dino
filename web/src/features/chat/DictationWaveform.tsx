import { useEffect, useRef } from "react";

const bars = Array.from({ length: 48 }, (_, index) => index);

/** Reads the existing mic stream without opening another microphone or playing audio. */
export function DictationWaveform({ stream }: { stream: MediaStream | null }) {
  const svg = useRef<SVGSVGElement>(null);
  useEffect(() => {
    if (!stream || !svg.current) return;
    const columns = svg.current.querySelectorAll("rect");
    let audio: AudioContext | undefined;
    let source: MediaStreamAudioSourceNode | undefined;
    let frame = 0;
    try {
      audio = new AudioContext();
      const analyser = audio.createAnalyser();
      analyser.fftSize = 1024;
      source = audio.createMediaStreamSource(stream);
      source.connect(analyser);
      void audio.resume().catch(() => {});
      const samples = new Uint8Array(analyser.fftSize);
      let lastPaint = -Infinity;
      const paint = (now: number) => {
        if (now - lastPaint >= 50) {
          lastPaint = now;
          analyser.getByteTimeDomainData(samples);
          columns.forEach((column, index) => {
            const start = Math.floor((index * samples.length) / columns.length);
            const end = Math.floor(
              ((index + 1) * samples.length) / columns.length,
            );
            let peak = 0;
            for (let i = start; i < end; i++)
              peak = Math.max(peak, Math.abs(samples[i]! - 128) / 128);
            const height = Math.max(2, Math.min(1, peak * 3) * 28);
            column.setAttribute("height", String(height));
            column.setAttribute("y", String((28 - height) / 2));
          });
        }
        frame = requestAnimationFrame(paint);
      };
      frame = requestAnimationFrame(paint);
    } catch {
      // Metering must never interrupt dictation on browsers without Web Audio.
    }
    return () => {
      cancelAnimationFrame(frame);
      source?.disconnect();
      void audio?.close().catch(() => {});
    };
  }, [stream]);

  return (
    <div className="flex min-w-0 flex-1 items-center gap-2 text-primary">
      <span
        className="size-1.5 shrink-0 rounded-full bg-current"
        aria-hidden="true"
      />
      <span role="status" className="sr-only">
        Recording audio. Use Stop dictation to finish.
      </span>
      <svg
        ref={svg}
        role="img"
        aria-label="Recording microphone audio"
        className="h-7 min-w-0 flex-1"
        viewBox="0 0 288 28"
        preserveAspectRatio="none"
      >
        {bars.map((index) => (
          <rect
            key={index}
            x={index * 6}
            y={13}
            width={3}
            height={2}
            rx={1.5}
            fill="currentColor"
          />
        ))}
      </svg>
    </div>
  );
}
