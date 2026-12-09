// The name and the retriever, linking home: on top of the menu, and (just the retriever) in the phone's top bar.
import type { ReactNode } from "react";

import { href, linkTo } from "../router.ts";

export function Brand({ markOnly, children }: { markOnly?: boolean; children?: ReactNode }) {
  return (
    <a className="brand" href={href("overview")} onClick={linkTo("overview")}>
      <img className="brand-mark" src="/mark.svg" alt={markOnly ? "SDRetriever" : ""} />
      {!markOnly && (
        <span>
          SDR<b>etriever</b>
        </span>
      )}
      {children}
    </a>
  );
}
