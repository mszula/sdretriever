// What a browser without WebUSB (Firefox, Safari, any on an iPhone) shows in place of the keys that connect a radio.
// The landing page draws it too, so nothing here may need the store.
import { tr } from "../i18n.ts";
import { Sign } from "./Pictures.tsx";

export function NoUsb() {
  return (
    <div className="no-usb">
      <Sign name="usb" />
      <b>{tr("Radios connect in Chrome or Edge")}</b>
      <small>{tr("On a computer. This browser doesn't support USB.")}</small>
    </div>
  );
}
