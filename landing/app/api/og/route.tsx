import type { NextRequest } from "next/server";
import { createDocOgImage } from "@/lib/og-image";

export const runtime = "nodejs";

export function GET(request: NextRequest) {
  const { searchParams } = request.nextUrl;
  const title = searchParams.get("title") ?? "RushDino Docs";
  const group = searchParams.get("group") ?? "Documentation";
  const description = searchParams.get("desc") ?? "Official RushDino user documentation.";

  const response = createDocOgImage({ title, description, group });
  response.headers.set("Cache-Control", "public, max-age=3600, s-maxage=86400");
  return response;
}
