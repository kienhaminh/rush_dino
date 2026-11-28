/** Who this conversation is with, centred over the top of the transcript
 * (RushDino Mock, Home board). A name-only pill: design.md §3 keeps the
 * mascot out of chat UI. It repeats the page's visually hidden heading, so
 * assistive technology skips it. */
export function ConversationTitle({ name }: { name: string }) {
  return (
    <div className="conversation-title" aria-hidden="true">
      <span className="truncate">{name}</span>
    </div>
  );
}
