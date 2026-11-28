import { useCallback, useEffect, useRef, useState } from "react";
import { dictationProtocols } from "@/lib/browserSession";

export type DictationPhase = "idle" | "connecting" | "listening" | "finalizing";
type Session = {
  stream?: MediaStream;
  silence?: MediaStream;
  peer?: RTCPeerConnection;
  channel?: RTCDataChannel;
  socket?: WebSocket;
  audio?: AudioContext;
  remoteAudio?: HTMLAudioElement;
  timer?: ReturnType<typeof setTimeout>;
  deadline?: ReturnType<typeof setTimeout>;
  finishing: boolean;
  heardSpeech: boolean;
};

const stopTracks = (stream?: MediaStream) =>
  stream?.getTracks().forEach((track) => track.stop());
const bytes = (value: string) => new TextEncoder().encode(value).length;

export function useDictation(onTranscript: (text: string) => void) {
  const [stream, setStream] = useState<MediaStream | null>(null);
  const [phase, setPhase] = useState<DictationPhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const session = useRef<Session | null>(null);
  const callback = useRef(onTranscript);
  useEffect(() => {
    callback.current = onTranscript;
  }, [onTranscript]);

  const cleanup = useCallback((active: Session) => {
    if (session.current !== active) return;
    session.current = null;
    setStream(null);
    clearTimeout(active.timer);
    clearTimeout(active.deadline);
    stopTracks(active.stream);
    stopTracks(active.silence);
    active.peer?.close();
    active.remoteAudio?.remove();
    active.socket?.close();
    void active.audio?.close().catch(() => {});
  }, []);

  const cancel = useCallback(() => {
    const active = session.current;
    if (active) cleanup(active);
    setPhase("idle");
  }, [cleanup]);

  useEffect(
    () => () => {
      if (session.current) cleanup(session.current);
    },
    [cleanup],
  );

  const stop = useCallback(async () => {
    const active = session.current;
    if (!active || active.finishing) return;
    if (
      !active.peer ||
      !active.socket ||
      active.socket.readyState !== WebSocket.OPEN
    ) {
      cancel();
      return;
    }
    active.finishing = true;
    clearTimeout(active.deadline);
    setPhase("finalizing");
    clearTimeout(active.timer);
    const fail = () => {
      if (session.current !== active) return;
      cleanup(active);
      setError("Could not finish dictation. Your draft is ready to review.");
      setPhase("idle");
    };
    active.timer = setTimeout(fail, 15000);
    try {
      try {
        const audio = new AudioContext();
        active.audio = audio;
        const destination = audio.createMediaStreamDestination();
        const source = audio.createConstantSource();
        source.offset.value = 0;
        source.connect(destination);
        source.start();
        active.silence = destination.stream;
        const sender = active.peer
          .getSenders()
          .find((item) => item.track?.kind === "audio");
        const replacing = sender?.replaceTrack(
          active.silence.getAudioTracks()[0] ?? null,
        );
        stopTracks(active.stream);
        await replacing;
        await audio.resume();
        await new Promise((resolve) => setTimeout(resolve, 600));
      } catch {
        stopTracks(active.stream);
      }
      if (session.current !== active) return;
      if (active.channel?.readyState !== "open")
        throw new Error("Channel closed");
      active.channel.send(JSON.stringify({ type: "session.close" }));
      active.socket.send(JSON.stringify({ type: "finish" }));
    } catch {
      fail();
    }
  }, [cancel, cleanup]);

  const start = useCallback(async () => {
    if (session.current) cleanup(session.current);
    const active: Session = { finishing: false, heardSpeech: false };
    session.current = active;
    active.deadline = setTimeout(() => {
      void stop();
    }, 285000);
    setError(null);
    setPhase("connecting");
    const alive = () => session.current === active;
    const fail = (message: string) => {
      if (!alive()) return;
      cleanup(active);
      setError(message);
      setPhase("idle");
    };
    active.timer = setTimeout(
      () => fail("Dictation took too long to connect. Try again."),
      30000,
    );
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
        },
        video: false,
      });
      if (!alive()) {
        stopTracks(stream);
        return;
      }
      active.stream = stream;
      setStream(stream);
      const peer = new RTCPeerConnection({ iceServers: [] });
      active.peer = peer;
      for (const track of stream.getAudioTracks()) {
        track.onended = () => {
          if (!active.finishing)
            fail("The microphone was disconnected. Try again.");
        };
        peer.addTrack(track, stream);
      }
      active.channel = peer.createDataChannel("oai-events");
      peer.ontrack = ({ track }) => {
        if (!alive()) return;
        const audio = document.createElement("audio");
        audio.muted = true;
        audio.autoplay = true;
        audio.srcObject = new MediaStream([track]);
        active.remoteAudio?.remove();
        active.remoteAudio = audio;
        document.body.appendChild(audio);
        void audio.play().catch(() => {});
      };
      peer.onconnectionstatechange = () => {
        if (!alive()) return;
        if (peer.connectionState === "connected" && !active.finishing) {
          clearTimeout(active.timer);
          setPhase("listening");
        } else if (peer.connectionState === "failed")
          fail("The microphone connection was interrupted. Try again.");
      };
      await peer.setLocalDescription(await peer.createOffer());
      if (!alive()) return;
      if (peer.iceGatheringState !== "complete")
        await new Promise<void>((resolve, reject) => {
          const timer = setTimeout(() => {
            peer.removeEventListener("icegatheringstatechange", changed);
            reject(new Error("ICE timeout"));
          }, 8000);
          const changed = () => {
            if (!alive() || peer.iceGatheringState === "complete") {
              clearTimeout(timer);
              peer.removeEventListener("icegatheringstatechange", changed);
              resolve();
            }
          };
          peer.addEventListener("icegatheringstatechange", changed);
        });
      if (!alive()) return;
      const sdp = peer.localDescription?.sdp;
      if (!sdp || bytes(sdp) > 64 * 1024) throw new Error("Invalid offer");
      const url = new URL("/api/ws/dictation", window.location.href);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      const socket = new WebSocket(url.toString(), dictationProtocols());
      active.socket = socket;
      socket.onopen = () => {
        if (alive()) socket.send(JSON.stringify({ type: "start", sdp }));
      };
      socket.onerror = () =>
        fail(
          "Could not connect dictation. Check the local server and try again.",
        );
      socket.onclose = () =>
        fail("The dictation connection closed. Your draft is ready to review.");
      socket.onmessage = (event) => {
        if (!alive()) return;
        try {
          if (typeof event.data !== "string" || bytes(event.data) > 96 * 1024)
            throw new Error("Invalid event");
          const payload: unknown = JSON.parse(event.data);
          if (!payload || typeof payload !== "object" || !("type" in payload))
            throw new Error("Invalid event");
          const data = payload as Record<string, unknown>;
          if (
            data.type === "answer" &&
            typeof data.sdp === "string" &&
            data.sdp.length > 0 &&
            bytes(data.sdp) <= 64 * 1024
          ) {
            void peer
              .setRemoteDescription({ type: "answer", sdp: data.sdp })
              .catch(() => fail("Could not connect dictation. Try again."));
          } else if (
            data.type === "transcript" &&
            typeof data.text === "string" &&
            bytes(data.text) <= 64 * 1024 &&
            typeof data.is_final === "boolean"
          ) {
            if (data.text.trim()) {
              active.heardSpeech = true;
              callback.current(data.text);
            }
          } else if (data.type === "finished" && active.finishing) {
            if (!active.heardSpeech)
              setError(
                "No speech was detected. Check your microphone and try again.",
              );
            cleanup(active);
            setPhase("idle");
          } else if (data.type === "error") {
            fail(
              typeof data.message === "string" &&
                data.message.trim() &&
                bytes(data.message) <= 1024
                ? data.message
                : "Dictation could not continue. Your draft is ready to review.",
            );
          } else throw new Error("Invalid event");
        } catch {
          fail(
            "Dictation returned an invalid response. Your draft is ready to review.",
          );
        }
      };
    } catch (failure) {
      const name = failure instanceof Error ? failure.name : "";
      fail(
        name === "NotAllowedError"
          ? "Allow microphone access in your browser to use dictation."
          : name === "NotFoundError"
            ? "No microphone is available."
            : "Could not start the microphone. Check its permission and try again.",
      );
    }
  }, [cleanup, stop]);

  return { phase, stream, error, start, stop, cancel };
}
