// One look for every live tool that takes the radio over (track aircraft, APRS, VDL2, sensors): what it does,
// the button, and while it runs a lamp with what it hears.
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

type Props = {
  icon: LucideIcon;
  title: string;
  /** One sentence on what the tool gives. */
  about: ReactNode;
  /** While running: what it has heard so far. */
  status?: ReactNode;
  active: boolean;
  actions: ReactNode;
};

export function ToolPanel({ icon: Icon, title, about, status, active, actions }: Props) {
  return (
    <section className="tool" data-active={active || undefined}>
      <span className="tool-icon" aria-hidden="true">
        <Icon size={20} />
      </span>
      <div className="tool-body">
        <h3>
          {title}
          {active && <span className="lamp on" aria-hidden="true" />}
        </h3>
        <p className="note">{active && status ? status : about}</p>
      </div>
      <div className="tool-actions">{actions}</div>
    </section>
  );
}
