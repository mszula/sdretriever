/** What the build says about itself (tools/version.ts). `commit` and `date` are empty when it doesn't know them. */
export type Version = { version: string; commit: string; date: string };

declare const __VERSION__: Version | undefined;

export const BUILD: Version = typeof __VERSION__ === "undefined" ? { version: "dev", commit: "", date: "" } : __VERSION__;
