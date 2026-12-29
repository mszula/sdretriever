// Web Serial (Chrome, Edge), as far as the app uses it: TypeScript's DOM library doesn't have it.

export type SerialPortLike = {
  open(o: { baudRate: number }): Promise<void>;
  close(): Promise<void>;
  readable: ReadableStream<Uint8Array> | null;
  writable: WritableStream<Uint8Array> | null;
  getInfo(): { usbVendorId?: number; usbProductId?: number };
};

export type SerialLike = {
  requestPort(o?: { filters: { usbVendorId: number; usbProductId?: number }[] }): Promise<SerialPortLike>;
  /** The plugged-in ports this origin already has permission for. */
  getPorts(): Promise<SerialPortLike[]>;
  addEventListener(type: "connect" | "disconnect", l: () => void): void;
};

export function serial(): SerialLike | null {
  return typeof navigator === "undefined" ? null : ((navigator as unknown as { serial?: SerialLike }).serial ?? null);
}
