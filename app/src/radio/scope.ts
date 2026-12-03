// The project compiles against the DOM lib, where the global postMessage is Window's. Inside a dedicated
// worker it takes a transfer list instead; this typed handle avoids mixing the DOM and WebWorker libs.
type WorkerScope = { postMessage(message: unknown, transfer?: Transferable[]): void };

export const scope = self as unknown as WorkerScope;
