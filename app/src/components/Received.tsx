// A picture received by radio, as it comes and as it was saved.
import { useEffect, useRef, type ReactNode } from "react";
import { tr } from "../i18n.ts";
import type { Drawn } from "../radio/protocol.ts";

/** One under way, its newest lines in view. */
export function LivePicture({ picture, alt }: { picture: Drawn; alt: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    c.width = picture.width;
    c.height = picture.height;
    c.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(picture.rgba), picture.width, picture.height), 0, 0);
    box.current?.scrollTo({ top: box.current.scrollHeight });
  }, [picture]);
  return (
    <div className="received" ref={box}>
      <canvas ref={canvas} role="img" aria-label={alt} />
    </div>
  );
}

/** `at`: when it was received, for the name of its file. */
export function SavedPicture({ image, width, height, alt, name, at, children }: { image: string; width: number; height: number; alt: string; name: string; at: number; children: ReactNode }) {
  return (
    <figure className="received-saved">
      <div className="received">
        <img src={image} alt={alt} width={width} height={height} />
      </div>
      <figcaption className="t-small muted">
        {children} ·{" "}
        <a href={image} download={`${name}-${new Date(at).toISOString().slice(0, 16).replace(":", "")}.jpg`}>
          {tr("Save picture")}
        </a>
      </figcaption>
    </figure>
  );
}
