import type { Metadata } from "next";
import { DocsPageView } from "@/components/docs/docs-page-view";
import { getAllDocSlugs, getDocPage, slugFromParams } from "@/lib/docs";

type PageProps = {
  params: Promise<{ slug?: string[] }>;
};

export function generateStaticParams() {
  return getAllDocSlugs().map((s) => ({
    slug: s === "index" ? [] : s.split("/"),
  }));
}

export async function generateMetadata({ params }: PageProps): Promise<Metadata> {
  const { slug: rawSlug } = await params;
  const slug = slugFromParams(rawSlug);
  const page = await getDocPage(slug, "/docs");
  if (!page) {
    return { title: "Not found — RushDino Docs" };
  }
  const canonicalPath = slug === "index" ? "" : `/${slug}`;
  const canonicalUrl = `https://docs.rushdino.app${canonicalPath}`;
  const description = page.description ?? "Official RushDino user documentation.";
  const ogUrl = `https://docs.rushdino.app/api/og?title=${encodeURIComponent(page.title)}&group=${encodeURIComponent(page.group)}&desc=${encodeURIComponent(description)}`;

  return {
    title: `${page.title} — RushDino Docs`,
    description,
    alternates: {
      canonical: canonicalUrl,
    },
    openGraph: {
      title: `${page.title} — RushDino Docs`,
      description,
      url: canonicalUrl,
      siteName: "RushDino Docs",
      type: "article",
      images: [
        {
          url: ogUrl,
          width: 1200,
          height: 630,
          alt: page.title,
        },
      ],
    },
    twitter: {
      card: "summary_large_image",
      title: `${page.title} — RushDino Docs`,
      description,
      images: [ogUrl],
    },
  };
}

export default async function DocsPage({ params }: PageProps) {
  const { slug: rawSlug } = await params;
  const slug = slugFromParams(rawSlug);
  return <DocsPageView slug={slug} basePath="/docs" />;
}
