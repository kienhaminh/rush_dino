import type { ReactNode } from "react";

export function PageHeading({
  title,
  subtitle,
  children,
}: {
  title: ReactNode;
  subtitle: string;
  children?: ReactNode;
}) {
  return (
    <header className="page-heading">
      <div className="page-heading-copy">
        <h1>{title}</h1>
        <p>{subtitle}</p>
      </div>
      {children ? <div className="actions">{children}</div> : null}
    </header>
  );
}
