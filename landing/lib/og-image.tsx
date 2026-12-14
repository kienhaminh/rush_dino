import fs from "node:fs";
import path from "node:path";
import { ImageResponse } from "next/og";

export const OG_SIZE = { width: 1200, height: 630 };

let cachedAppIconDataUri: string | null = null;

function getAppIconDataUri(): string {
  if (!cachedAppIconDataUri) {
    const iconPath = path.join(process.cwd(), "public", "app-icon.png");
    const b64 = fs.readFileSync(iconPath).toString("base64");
    cachedAppIconDataUri = `data:image/png;base64,${b64}`;
  }
  return cachedAppIconDataUri;
}

export function createLandingOgImage(): ImageResponse {
  const iconSrc = getAppIconDataUri();

  return new ImageResponse(
    (
      <div
        style={{
          width: "100%",
          height: "100%",
          display: "flex",
          flexDirection: "column",
          justifyContent: "space-between",
          padding: "64px 72px",
          backgroundColor: "#09090F",
          backgroundImage:
            "radial-gradient(circle at 78% 20%, rgba(91, 91, 214, 0.36), transparent 55%), radial-gradient(circle at 18% 85%, rgba(172, 123, 232, 0.22), transparent 50%)",
          color: "#F5F5F5",
          fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "18px" }}>
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            src={iconSrc}
            alt=""
            width={52}
            height={52}
            style={{ borderRadius: "12px" }}
          />
          <span style={{ fontSize: "30px", fontWeight: 700, letterSpacing: "-0.02em" }}>
            RushDino
          </span>
          <span
            style={{
              marginLeft: "8px",
              padding: "6px 14px",
              borderRadius: "9999px",
              backgroundColor: "rgba(91, 91, 214, 0.24)",
              border: "1px solid rgba(139, 147, 255, 0.4)",
              color: "#C3C8FF",
              fontSize: "16px",
              fontWeight: 600,
            }}
          >
            Open source · Self-hosted
          </span>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: "20px", maxWidth: "940px" }}>
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              fontSize: "64px",
              fontWeight: 700,
              lineHeight: 1.08,
              letterSpacing: "-0.03em",
            }}
          >
            <span>Your AI bots. Your server.</span>
            <span style={{ color: "#9BA3FF" }}>Your subscription.</span>
          </div>
          <p
            style={{
              margin: 0,
              fontSize: "26px",
              lineHeight: 1.45,
              color: "#A8A8B8",
            }}
          >
            Turn Claude Code, Codex, OpenCode and Antigravity into teammates you talk to in one chat.
          </p>
        </div>

        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            borderTop: "1px solid rgba(255, 255, 255, 0.12)",
            paddingTop: "24px",
            fontSize: "20px",
            color: "#8B93FF",
            fontWeight: 600,
          }}
        >
          <span>rushdino.app</span>
          <span style={{ color: "#9696A8", fontWeight: 500 }}>macOS · Linux · Windows</span>
        </div>
      </div>
    ),
    OG_SIZE,
  );
}

export function createDocOgImage({
  title,
  description,
  group,
}: {
  title: string;
  description?: string;
  group?: string;
}): ImageResponse {
  const iconSrc = getAppIconDataUri();
  const safeTitle = title.slice(0, 80);
  const safeDesc = (description ?? "Official RushDino user documentation.").slice(0, 160);
  const safeGroup = (group ?? "Documentation").slice(0, 40).toUpperCase();

  return new ImageResponse(
    (
      <div
        style={{
          width: "100%",
          height: "100%",
          display: "flex",
          flexDirection: "column",
          justifyContent: "space-between",
          padding: "64px 72px",
          backgroundColor: "#0E0E14",
          backgroundImage:
            "radial-gradient(circle at 82% 18%, rgba(91, 91, 214, 0.32), transparent 52%), radial-gradient(circle at 12% 88%, rgba(79, 123, 255, 0.18), transparent 48%)",
          color: "#F5F5F5",
          fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "16px" }}>
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            src={iconSrc}
            alt=""
            width={48}
            height={48}
            style={{ borderRadius: "10px" }}
          />
          <span style={{ fontSize: "28px", fontWeight: 700, letterSpacing: "-0.02em" }}>
            RushDino
          </span>
          <span
            style={{
              padding: "5px 12px",
              borderRadius: "8px",
              backgroundColor: "#1D1E3D",
              color: "#8B93FF",
              fontSize: "18px",
              fontWeight: 600,
            }}
          >
            Docs
          </span>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: "18px", maxWidth: "980px" }}>
          <span
            style={{
              fontSize: "18px",
              fontWeight: 700,
              letterSpacing: "0.08em",
              color: "#8B93FF",
            }}
          >
            {safeGroup}
          </span>
          <div
            style={{
              fontSize: "60px",
              fontWeight: 700,
              lineHeight: 1.1,
              letterSpacing: "-0.03em",
              color: "#FFFFFF",
            }}
          >
            {safeTitle}
          </div>
          <p
            style={{
              margin: 0,
              fontSize: "26px",
              lineHeight: 1.45,
              color: "#A8A8B8",
            }}
          >
            {safeDesc}
          </p>
        </div>

        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            borderTop: "1px solid rgba(255, 255, 255, 0.12)",
            paddingTop: "24px",
            fontSize: "20px",
            color: "#8B93FF",
            fontWeight: 600,
          }}
        >
          <span>docs.rushdino.app</span>
          <span style={{ color: "#9696A8", fontWeight: 500 }}>Guides · Install · CLI</span>
        </div>
      </div>
    ),
    OG_SIZE,
  );
}
