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
    return { title: "Not found · RushDino Docs" };
  }
  const canonicalPath = slug === "index" ? "" : `/${slug}`;
  return {
    title: `${page.title} · RushDino Docs`,
    description: page.description ?? "RushDino documentation.",
    alternates: {
      canonical: `https://docs.rushdino.app${canonicalPath}`,
    },
  };
}

export default async function DocsPage({ params }: PageProps) {
  const { slug: rawSlug } = await params;
  const slug = slugFromParams(rawSlug);
  return <DocsPageView slug={slug} basePath="/docs" />;
}
