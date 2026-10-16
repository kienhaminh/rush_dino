import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import { Grip, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import "./WorkflowPopup.css";

type PopupGeometry = {
  left: number;
  top: number;
  width: number;
  height: number;
};

type InteractionKind = "move" | "resize";

type PointerInteraction = {
  kind: InteractionKind;
  pointerId: number;
  startX: number;
  startY: number;
  origin: PopupGeometry;
};

type WorkflowPopupProps = {
  open: boolean;
  children: ReactNode;
  header: ReactNode;
};

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

function clampGeometry(geometry: PopupGeometry, width: number, height: number) {
  const availableWidth = Math.max(0, width - 16);
  const availableHeight = Math.max(0, height - 16);
  const maxWidth = availableWidth;
  const maxHeight = availableHeight;
  const popupWidth = clamp(geometry.width, Math.min(280, maxWidth), maxWidth);
  const popupHeight = clamp(
    geometry.height,
    Math.min(160, maxHeight),
    maxHeight,
  );

  return {
    left: clamp(geometry.left, 8, Math.max(8, width - 8 - popupWidth)),
    top: clamp(geometry.top, 8, Math.max(8, height - 8 - popupHeight)),
    width: popupWidth,
    height: popupHeight,
  };
}

function clampResizeGeometry(
  geometry: PopupGeometry,
  width: number,
  height: number,
) {
  const left = clamp(geometry.left, 8, Math.max(8, width - 8));
  const top = clamp(geometry.top, 8, Math.max(8, height - 8));
  const maxWidth = Math.max(0, width - 8 - left);
  const maxHeight = Math.max(0, height - 8 - top);

  return {
    left,
    top,
    width: clamp(geometry.width, Math.min(280, maxWidth), maxWidth),
    height: clamp(geometry.height, Math.min(160, maxHeight), maxHeight),
  };
}

export function WorkflowPopup({ open, children, header }: WorkflowPopupProps) {
  const popupRef = useRef<HTMLElement>(null);
  const geometryRef = useRef<PopupGeometry | null>(null);
  const interactionRef = useRef<PointerInteraction | null>(null);
  const [geometry, setGeometry] = useState<PopupGeometry | null>(null);

  const stageElement = useCallback(
    () =>
      popupRef.current?.closest<HTMLElement>(".workflow-canvas-stage") ?? null,
    [],
  );

  const commitGeometry = useCallback(
    (candidate: PopupGeometry) => {
      const popup = popupRef.current;
      const stage = stageElement();
      if (!popup || !stage) return null;

      const bounded = clampGeometry(
        candidate,
        stage.clientWidth,
        stage.clientHeight,
      );
      if (!open) {
        bounded.top = clamp(
          candidate.top,
          8,
          Math.max(8, stage.clientHeight - 8 - popup.offsetHeight),
        );
      }
      geometryRef.current = bounded;
      setGeometry(bounded);
      return bounded;
    },
    [open, stageElement],
  );

  const commitResizeGeometry = useCallback(
    (candidate: PopupGeometry) => {
      const stage = stageElement();
      if (!popupRef.current || !stage) return null;

      const bounded = clampResizeGeometry(
        candidate,
        stage.clientWidth,
        stage.clientHeight,
      );
      geometryRef.current = bounded;
      setGeometry(bounded);
      return bounded;
    },
    [stageElement],
  );

  const readGeometry = useCallback(() => {
    const popup = popupRef.current;
    const stage = stageElement();
    if (!popup || !stage) return null;

    const stageRect = stage.getBoundingClientRect();
    const stageLeft = stageRect.left + stage.clientLeft;
    const stageTop = stageRect.top + stage.clientTop;
    const currentRect = popup.getBoundingClientRect();
    let height = currentRect.height;

    if (popup.classList.contains("collapsed")) {
      popup.classList.remove("collapsed");
      height = popup.getBoundingClientRect().height;
      popup.classList.add("collapsed");
    }

    return clampGeometry(
      {
        left: currentRect.left - stageLeft,
        top: currentRect.top - stageTop,
        width: currentRect.width,
        height,
      },
      stage.clientWidth,
      stage.clientHeight,
    );
  }, [stageElement]);

  useLayoutEffect(() => {
    const stage = stageElement();
    if (!stage || typeof ResizeObserver === "undefined") return;

    const observer = new ResizeObserver(() => {
      const current = geometryRef.current;
      if (current) commitGeometry(current);
    });
    observer.observe(stage);
    return () => observer.disconnect();
  }, [commitGeometry, stageElement]);

  useLayoutEffect(() => {
    if (open && geometryRef.current) commitGeometry(geometryRef.current);
  }, [commitGeometry, open]);

  const startInteraction = (
    kind: InteractionKind,
    event: PointerEvent<HTMLButtonElement>,
  ) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const origin = commitGeometry(
      geometryRef.current ??
        readGeometry() ?? {
          left: 8,
          top: 8,
          width: 280,
          height: 160,
        },
    );
    if (!origin) return;

    interactionRef.current = {
      kind,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      origin,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const updateInteraction = (event: PointerEvent<HTMLButtonElement>) => {
    event.preventDefault();
    event.stopPropagation();
    const interaction = interactionRef.current;
    if (!interaction || interaction.pointerId !== event.pointerId) return;

    const deltaX = event.clientX - interaction.startX;
    const deltaY = event.clientY - interaction.startY;
    if (interaction.kind === "move") {
      commitGeometry({
        ...interaction.origin,
        left: interaction.origin.left + deltaX,
        top: interaction.origin.top + deltaY,
      });
    } else {
      commitResizeGeometry({
        ...interaction.origin,
        width: interaction.origin.width + deltaX,
        height: interaction.origin.height + deltaY,
      });
    }
  };

  const finishInteraction = (event: PointerEvent<HTMLButtonElement>) => {
    event.stopPropagation();
    if (interactionRef.current?.pointerId === event.pointerId)
      interactionRef.current = null;
  };

  const adjustWithKeyboard = (
    kind: InteractionKind,
    event: KeyboardEvent<HTMLButtonElement>,
  ) => {
    event.stopPropagation();
    if (
      !["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)
    )
      return;

    event.preventDefault();
    const current = geometryRef.current ?? readGeometry();
    if (!current) return;
    const step = event.shiftKey ? 32 : 8;
    const delta =
      event.key === "ArrowLeft" || event.key === "ArrowUp" ? -step : step;

    if (kind === "move") {
      commitGeometry({
        ...current,
        left:
          current.left +
          (event.key === "ArrowLeft" || event.key === "ArrowRight" ? delta : 0),
        top:
          current.top +
          (event.key === "ArrowUp" || event.key === "ArrowDown" ? delta : 0),
      });
    } else {
      commitResizeGeometry({
        ...current,
        width:
          current.width +
          (event.key === "ArrowLeft" || event.key === "ArrowRight" ? delta : 0),
        height:
          current.height +
          (event.key === "ArrowUp" || event.key === "ArrowDown" ? delta : 0),
      });
    }
  };

  const style = geometry
    ? {
        top: `${geometry.top}px`,
        right: "auto",
        bottom: "auto",
        left: `${geometry.left}px`,
        width: `${geometry.width}px`,
        ...(open ? { height: `${geometry.height}px` } : {}),
      }
    : undefined;

  return (
    <section
      ref={popupRef}
      className={`workflow-hub${open ? "" : " collapsed"}`}
      aria-label="Workflow details"
      style={style}
      onPointerDown={(event) => event.stopPropagation()}
      onPointerMove={(event) => event.stopPropagation()}
      onPointerUp={(event) => event.stopPropagation()}
      onPointerCancel={(event) => event.stopPropagation()}
      onClick={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.stopPropagation()}
      onWheel={(event) => event.stopPropagation()}
      onKeyDown={(event) => event.stopPropagation()}
    >
      <div className="workflow-hub-header workflow-popup-header">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          className="workflow-popup-move"
          aria-label="Move workflow details"
          title="Move workflow details"
          onPointerDown={(event) => startInteraction("move", event)}
          onPointerMove={updateInteraction}
          onPointerUp={finishInteraction}
          onPointerCancel={finishInteraction}
          onLostPointerCapture={finishInteraction}
          onKeyDown={(event) => adjustWithKeyboard("move", event)}
        >
          <Grip aria-hidden="true" />
        </Button>
        {header}
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          className="workflow-popup-reset"
          aria-label="Reset workflow details position"
          title="Reset workflow details position"
          onClick={() => {
            geometryRef.current = null;
            setGeometry(null);
          }}
        >
          <RotateCcw aria-hidden="true" />
        </Button>
      </div>
      {children}
      {open ? (
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          className="workflow-popup-resize"
          aria-label="Resize workflow details"
          title="Resize workflow details"
          onPointerDown={(event) => startInteraction("resize", event)}
          onPointerMove={updateInteraction}
          onPointerUp={finishInteraction}
          onPointerCancel={finishInteraction}
          onLostPointerCapture={finishInteraction}
          onKeyDown={(event) => adjustWithKeyboard("resize", event)}
        >
          <Grip aria-hidden="true" />
        </Button>
      ) : null}
    </section>
  );
}
