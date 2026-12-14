import Link from "next/link";
import { notFound } from "next/navigation";
import { getDocPage } from "@/lib/docs";
import { DocsArticleEffects } from "./docs-article-effects";
import { DocsToc } from "./docs-toc";

function docHref(slug: string, basePath: "" | "/docs"): string {
  return slug === "index" ? basePath || "/" : `${basePath}/${slug}`;
}

export async function DocsPageView({
  slug,
  basePath,
}: {
  slug: string;
  basePath: "" | "/docs";
}) {
  const page = await getDocPage(slug, basePath);
  if (!page) {
    notFound();
  }

  const isHub = slug === "index";

  return (
    <div className="flex min-w-0 items-start gap-10">
      <div className={`min-w-0 flex-1 ${isHub ? "max-w-[920px]" : "max-w-[760px]"}`}>
        {isHub ? (
          <header className="mb-10 flex flex-col items-center border-b border-hair pb-8 text-center">
            {/* eslint-disable-next-line @next/next/no-img-element -- static mascot portrait */}
            <img
              src="/bots/dino-hello.webp"
              alt="Dino"
              width={92}
              height={92}
              className="mb-4 size-[92px]"
              draggable={false}
            />
            <h1 className="text-[clamp(2rem,1.5rem+1.6vw,2.75rem)] leading-[1.08] font-semibold tracking-[-0.03em] text-fg">
              {page.title}
            </h1>
            {page.description ? (
              <p className="mt-3 max-w-[36rem] text-[16px] leading-[1.6] text-fg-muted">
                {page.description}
              </p>
            ) : null}
          </header>
        ) : (
          <header className="mb-8 border-b border-hair pb-6">
            <p className="mb-2 text-[12px] font-semibold tracking-[0.06em] text-accent-text uppercase">
              {page.group}
            </p>
            <h1 className="text-[clamp(1.85rem,1.4rem+1.4vw,2.5rem)] leading-[1.12] font-semibold tracking-[-0.028em] text-fg">
              {page.title}
            </h1>
            {page.description ? (
              <p className="mt-3 text-[16px] leading-[1.6] text-fg-muted">{page.description}</p>
            ) : null}
          </header>
        )}

        <article
          className="docs-prose"
          dangerouslySetInnerHTML={{ __html: page.html }}
        />

        <DocsArticleEffects slug={page.slug} />

        <footer className="mt-14 border-t border-hair pt-6">
          <div className="mb-6 flex items-center justify-between text-[13px] text-fg-subtle">
            <a
              href={page.githubEditUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1.5 transition-colors hover:text-fg"
            >
              Edit this page on GitHub
              <span aria-hidden>↗</span>
            </a>
          </div>

          <div className="grid gap-3 sm:grid-cols-2">
            {page.prev ? (
              <Link
                href={docHref(page.prev.slug, basePath)}
                className="group flex flex-col gap-1 rounded-[12px] border border-hair bg-surface p-4 transition-colors hover:border-border-strong hover:bg-item"
              >
                <span className="text-[12px] font-medium text-fg-subtle">← Previous</span>
                <span className="text-[14px] font-semibold text-fg group-hover:text-accent-text">
                  {page.prev.title}
                </span>
              </Link>
            ) : (
              <div />
            )}
            {page.next ? (
              <Link
                href={docHref(page.next.slug, basePath)}
                className="group flex flex-col items-end gap-1 rounded-[12px] border border-hair bg-surface p-4 text-right transition-colors hover:border-border-strong hover:bg-item"
              >
                <span className="text-[12px] font-medium text-fg-subtle">Next →</span>
                <span className="text-[14px] font-semibold text-fg group-hover:text-accent-text">
                  {page.next.title}
                </span>
              </Link>
            ) : (
              <div />
            )}
          </div>
        </footer>
      </div>

      {!isHub ? <DocsToc items={page.toc} /> : null}
    </div>
  );
}
