import type { ReactNode } from "react";

export function ToolbarGroup({
  children,
  label,
  className = "",
}: {
  children: ReactNode;
  label: string;
  className?: string;
}) {
  return (
    <div className={"toolbar-group " + className} role="group" aria-label={label}>
      {children}
    </div>
  );
}
