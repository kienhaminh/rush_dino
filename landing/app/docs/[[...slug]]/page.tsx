import { docsMetadata, docsPage, type PageProps } from "@/components/docs/docs-route";

export { generateStaticParams } from "@/components/docs/docs-route";

export function generateMetadata(props: PageProps) {
  return docsMetadata(props, "/docs");
}

export default function DocsPage(props: PageProps) {
  return docsPage(props, "/docs");
}
