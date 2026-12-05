import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

type Props = {
  title: string;
  icon?: LucideIcon;
  color?: string;
  /** One line under the title: what is on the page, or how much of it. */
  sub?: ReactNode;
  children?: ReactNode;
};

export function PageHead({ title, icon: Icon, color, sub, children }: Props) {
  return (
    <header className="page-head" style={color ? ({ "--swatch": color } as React.CSSProperties) : undefined}>
      <div className="page-title">
        {Icon && <Icon className="icon" size={24} aria-hidden="true" />}
        <h1>{title}</h1>
      </div>
      {sub && <p className="page-sub">{sub}</p>}
      {children}
    </header>
  );
}
