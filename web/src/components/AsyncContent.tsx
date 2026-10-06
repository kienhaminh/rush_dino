import type { ReactNode } from "react";
import { AlertCircle, LoaderCircle } from "lucide-react";
import { messageOf } from "../lib/http";

export function AsyncContent({
  pending,
  error,
  retry,
  children,
}: {
  pending: boolean;
  error: unknown;
  retry: () => unknown;
  children: ReactNode;
}) {
  if (pending)
    return (
      <div className="empty" role="status">
        <LoaderCircle className="spinner" size={24} />
        <p>Loading workspace…</p>
      </div>
    );
  if (error)
    return (
      <div className="empty" role="alert">
        <AlertCircle size={28} />
        <h2>Unable to load workspace</h2>
        <p>{messageOf(error)}</p>
        <button className="primary" onClick={retry}>
          Try again
        </button>
      </div>
    );
  return children;
}

export function EmptyState({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children?: ReactNode;
}) {
  return (
    <div className="empty">
      <img className="empty-mark" src="/app-icon.png" alt="" />
      <h2>{title}</h2>
      <p>{description}</p>
      {children}
    </div>
  );
}

export function ErrorNotice({ error }: { error: unknown }) {
  return error ? (
    <p className="error-notice" role="alert">
      {messageOf(error)}
    </p>
  ) : null;
}
