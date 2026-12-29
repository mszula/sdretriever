// A HackRF whose PortaPack shows its own menu can't be connected like other radios: a line that switches it over.
import { tr } from "../i18n.ts";
import type { PortaPackState } from "../portapack.ts";
import { LinkButton } from "./ui.tsx";

export function PortaPackLine({ state, onSwitch, onConnect }: { state: PortaPackState; onSwitch: () => void; onConnect: () => void }) {
  switch (state) {
    case null:
      return null;
    case "maybe":
      return (
        <span>
          {tr("A HackRF with a PortaPack?")} <LinkButton onClick={onSwitch}>{tr("Switch it to HackRF mode")}</LinkButton>
        </span>
      );
    case "here":
      return <LinkButton onClick={onSwitch}>{tr("Switch the PortaPack to HackRF mode")}</LinkButton>;
    case "switching":
      return <span role="status">{tr("switching the PortaPack…")}</span>;
    case "switched":
      return (
        <span role="status">
          {tr("The PortaPack is in HackRF mode.")} <LinkButton onClick={onConnect}>{tr("Connect it")}</LinkButton>
        </span>
      );
    case "deaf":
      return <span role="alert">{tr("The PortaPack didn't answer. Choose HackRF on its screen.")}</span>;
  }
}
