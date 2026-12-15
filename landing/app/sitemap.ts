import type { MetadataRoute } from "next";
import { getAllDocSlugs } from "@/lib/docs";

export default function sitemap(): MetadataRoute.Sitemap {
  const now = new Date();
  const docUrls: MetadataRoute.Sitemap = getAllDocSlugs().map((slug) => ({
    url: slug === "index" ? "https://docs.rushdino.app" : `https://docs.rushdino.app/${slug}`,
    lastModified: now,
    changeFrequency: "weekly",
    priority: slug === "index" ? 0.9 : 0.7,
  }));

  return [
    {
      url: "https://rushdino.app",
      lastModified: now,
      changeFrequency: "weekly",
      priority: 1,
    },
    ...docUrls,
  ];
}
