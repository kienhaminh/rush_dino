import { createLandingOgImage, OG_SIZE } from "@/lib/og-image";

export const runtime = "nodejs";
export const size = OG_SIZE;
export const contentType = "image/png";
export const alt = "RushDino — Your coding agents, working as one team";

export default function Image() {
  return createLandingOgImage();
}
