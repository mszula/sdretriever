/** What the build says about itself (tools/version.ts). `commit` and `date` are empty when it doesn't know them. */
export type Version = { version: string; commit: string; date: string };

declare const __VERSION__: Version | undefined;
declare const __COUNTS_VISITS__: boolean | undefined;

export const BUILD: Version = typeof __VERSION__ === "undefined" ? { version: "dev", commit: "", date: "" } : __VERSION__;

/** Whether this build counts visits (`visits` in vite.config.ts), so that the page can say so. */
export const COUNTS_VISITS: boolean = typeof __COUNTS_VISITS__ !== "undefined" && __COUNTS_VISITS__;
