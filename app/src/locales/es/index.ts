// Spanish: the English source strings of the code mapped to Spanish, split by the part of the app they belong to.
import type { Dict } from "../../i18n.ts";
import { core } from "./core.ts";
import { decoders } from "./decoders.ts";
import { detail } from "./detail.ts";
import { misc } from "./misc.ts";
import { project } from "./project.ts";

/** The parts, for the test that checks they do not disagree on a string. */
export const PARTS: Record<string, Dict> = { core, detail, decoders, misc, project };

/** The whole dictionary. */
export const dict: Dict = { ...core, ...detail, ...decoders, ...misc, ...project };
