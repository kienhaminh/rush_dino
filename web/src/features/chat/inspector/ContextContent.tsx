import { Fragment, useMemo } from "react";
import { Separator } from "@/components/ui/separator";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import { CodeBlock } from "@/components/conversation/CodeBlock";
import { MarkdownContent } from "@/components/conversation/MarkdownContent";
import { contextBlocks, formatContextText } from "./context-content-blocks";

function FormattedText({ content }: { content: string }) {
  let formatted: string | undefined;
  try {
    const value: unknown = JSON.parse(content);
    if (value && typeof value === "object")
      formatted = JSON.stringify(value, null, 2);
  } catch {
    /* Prose and partial JSON remain readable as text. */
  }
  if (formatted) return <CodeBlock language="json" code={formatted} />;

  return <MarkdownContent content={formatContextText(content)} />;
}

export function ContextContent({
  label,
  content,
}: {
  label: string;
  content: string;
}) {
  const blocks = useMemo(() => contextBlocks(label, content), [label, content]);
  return (
    <div className="flex min-w-0 flex-col gap-5">
      {blocks.map((block, index) => (
        <Fragment key={index}>
          {index > 0 && <Separator />}
          <section
            className="flex min-w-0 flex-col gap-3"
            aria-label={block.title ? `${block.title} ${index + 1}` : label}
          >
            {block.title && (
              <h3 className="text-sm font-semibold">{block.title}</h3>
            )}
            <FormattedText content={block.body} />
            {block.schema && (
              <Accordion>
                <AccordionItem value="schema">
                  <AccordionTrigger>Parameters</AccordionTrigger>
                  <AccordionContent>
                    <CodeBlock language="json" code={block.schema} />
                  </AccordionContent>
                </AccordionItem>
              </Accordion>
            )}
          </section>
        </Fragment>
      ))}
    </div>
  );
}
