import { docsMetadata, docsPage, type PageProps } from "@/components/docs/docs-route";

export { generateStaticParams } from "@/components/docs/docs-route";

export function generateMetadata(props: PageProps) {
  return docsMetadata(props, "");
}

export default function DocsSitePage(props: PageProps) {
  return docsPage(props, "");
}
