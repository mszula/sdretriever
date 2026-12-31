// The controls. A Key moves a radio: it has travel, and for as long as the radio does what it says it stays pressed
// and its sign is lit. A pressed key is the same key: its face, size and place never change. A Button moves data and
// is flat. What can't be used now is hatched and says why next to it (Why), never in a tooltip.
import { Fragment, useId, useRef, type ButtonHTMLAttributes, type CSSProperties, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from "react";

import { num, tr } from "../i18n.ts";
import type { Ink, SignatureKind } from "../inks.ts";
import { Signature } from "./Signature.tsx";

type Btn = ButtonHTMLAttributes<HTMLButtonElement>;
const cls = (...names: (string | false | undefined)[]) => names.filter(Boolean).join(" ");

// ---------- small signs, for the few buttons without words ----------

const ICONS = {
  play: <path className="f" d="M5 3l12 7-12 7z" />,
  stop: <rect className="f" x="4" y="4" width="12" height="12" />,
  record: <circle className="f" cx="10" cy="10" r="6" />,
  lamp: <circle className="lamp" cx="10" cy="10" r="6" />,
  close: <path d="M5 5l10 10M15 5L5 15" />,
  up: <path d="M5 12l5-5 5 5" />,
  down: <path d="M5 8l5 5 5-5" />,
  left: <path d="M12 5l-5 5 5 5" />,
  right: <path d="M8 5l5 5-5 5" />,
  star: <path d="M10 2.5l2.3 4.9 5.2.7-3.8 3.7 1 5.3-4.7-2.6-4.7 2.6 1-5.3L2.5 8.1l5.2-.7z" />,
  bell: <path d="M4 14h12M5.5 14V9a4.5 4.5 0 0 1 9 0v5M9 17h2" />,
  hide: <path d="M3 3l14 14M8 5.3A8 8 0 0 1 18 10a11 11 0 0 1-2 2.7M5.2 6.8A11 11 0 0 0 2 10a8.6 8.6 0 0 0 10 4.7" />,
  yes: <path d="M4 10.5l4 4 8-9" />,
  no: <path d="M5 10h10" />,
  plus: <path d="M10 4v12M4 10h12" />,
  minus: <path d="M4 10h12" />,
};
export type IconName = keyof typeof ICONS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 20 20" aria-hidden="true">
      {ICONS[name]}
    </svg>
  );
}

// ---------- keys: they move a radio ----------

/** `on`: the radio is doing it now; needs an icon, which is what lights up. `other`: the label the key has in its
 *  other state. It keeps room for the longer one, so that pressing it moves nothing around it. */
type KeyProps = Btn & { on?: boolean; big?: boolean; light?: boolean; icon?: IconName; other?: string };

export function Key({ on, big, light, icon, other, children, className, ...rest }: KeyProps) {
  return (
    <button type="button" className={cls("key", big && "big", light && "light", rest.disabled && "hatch", className)} data-on={on || undefined} {...rest}>
      {icon && <Icon name={icon} />}
      {other === undefined ? (
        children
      ) : (
        <span className="either">
          <span>{children}</span>
          <span aria-hidden="true">{other}</span>
        </span>
      )}
    </button>
  );
}

/** The key of a longer job: starts it, stays pressed while it goes on, and ends it. */
export function JobKey({
  running, start, end, onStart, onEnd, disabled, ...key
}: Omit<KeyProps, "on" | "icon" | "other" | "onClick"> & { running: boolean; start: string; end: string; onStart: () => void; onEnd: () => void }) {
  return (
    <Key light on={running} icon={running ? "stop" : "play"} other={running ? start : end} disabled={disabled && !running} onClick={running ? onEnd : onStart} {...key}>
      {running ? end : start}
    </Key>
  );
}

/** A key with a choice of what it does. The label always says what will happen. */
export function SplitKey({
  options, value, onPick, pickLabel, ...key
}: KeyProps & { options: [string, string][]; value: string; onPick: (v: string) => void; pickLabel: string }) {
  return (
    <span className="split">
      <Key {...key} />
      <span className={cls("key pick", key.big && "big", key.light && "light", key.disabled && "hatch")} data-off={key.disabled || undefined}>
        <select aria-label={pickLabel} value={value} onChange={(e) => onPick(e.target.value)} disabled={key.disabled}>
          {options.map(([v, t]) => (
            <option key={v} value={v}>
              {t}
            </option>
          ))}
        </select>
        <Icon name="down" />
      </span>
    </span>
  );
}

/** One of several, like the band keys of an old set: pressing one lets the previous one go. */
export function KeyGroup<T extends string>({ options, value, onPick, label }: { options: [T, string, string?][]; value: T; onPick: (v: T) => void; label: string }) {
  const refs = useRef<Partial<Record<T, HTMLButtonElement | null>>>({});
  const move = (d: number) => {
    const i = options.findIndex(([v]) => v === value);
    const next = options[(i + d + options.length) % options.length][0];
    onPick(next);
    refs.current[next]?.focus();
  };
  return (
    <div className="keys" role="radiogroup" aria-label={label}>
      {options.map(([v, t, title]) => (
        <button
          key={v}
          type="button"
          role="radio"
          aria-checked={v === value}
          tabIndex={v === value ? 0 : -1}
          title={title}
          ref={(el) => {
            refs.current[v] = el;
          }}
          onClick={() => onPick(v)}
          onKeyDown={(e) => {
            const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
            if (!d) return;
            e.preventDefault();
            move(d);
          }}
        >
          {t}
        </button>
      ))}
    </div>
  );
}

// ---------- buttons: they move data ----------

export function Button({ icon, children, square, className, ...rest }: Btn & { icon?: IconName; square?: boolean }) {
  return (
    <button type="button" className={cls("btn", square && "square", rest.disabled && "hatch", className)} {...rest}>
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

export function IconButton({ icon, label, pressed, ...rest }: Btn & { icon: IconName; label: string; pressed?: boolean }) {
  return <Button square icon={icon} aria-label={label} title={label} aria-pressed={pressed} {...rest} />;
}

export function LinkButton({ className, ...rest }: Btn) {
  return <button type="button" className={cls("link", className)} {...rest} />;
}

/** A control together with the reason it can't be used now (null: it can). */
export function Why({ reason, children }: { reason?: string | null; children: ReactNode }) {
  if (!reason) return children;
  return (
    <div className="why">
      {children}
      <p>{reason}</p>
    </div>
  );
}

// ---------- fields ----------

type FieldProps = { label: string; hint?: ReactNode; width?: number; hideLabel?: boolean };

export function Field({ label, hint, unit, error, width, hideLabel, ...rest }: InputHTMLAttributes<HTMLInputElement> & FieldProps & { unit?: string; error?: string | null }) {
  const id = useId();
  return (
    <div className="field" style={{ width }}>
      <label className={hideLabel ? "sr" : "lab"} htmlFor={id}>
        {label}
      </label>
      <div className={cls("box", !!error && "bad")}>
        <input id={id} aria-invalid={error ? true : undefined} aria-describedby={hint || error ? `${id}h` : undefined} {...rest} />
        {unit && <span className="unit">{unit}</span>}
      </div>
      {(error || hint) && (
        <p className={error ? "err" : "hint"} id={`${id}h`}>
          {error || hint}
        </p>
      )}
    </div>
  );
}

/** Longer text: a note. Grows with what is written in it. */
export function Note({ label, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement> & { label: string }) {
  const id = useId();
  return (
    <div className="field">
      <label className="lab" htmlFor={id}>
        {label}
      </label>
      <textarea id={id} className="note" rows={3} {...rest} />
    </div>
  );
}

export function Select({ label, hint, width, hideLabel, options, ...rest }: SelectHTMLAttributes<HTMLSelectElement> & FieldProps & { options: [string | number, string][] }) {
  const id = useId();
  return (
    <div className="field" style={{ width }}>
      <label className={hideLabel ? "sr" : "lab"} htmlFor={id}>
        {label}
      </label>
      <select id={id} className="select" aria-describedby={hint ? `${id}h` : undefined} {...rest}>
        {options.map(([v, t]) => (
          <option key={v} value={v}>
            {t}
          </option>
        ))}
      </select>
      {hint && (
        <p className="hint" id={`${id}h`}>
          {hint}
        </p>
      )}
    </div>
  );
}

export function Checkbox({ children, hint, ...rest }: InputHTMLAttributes<HTMLInputElement> & { hint?: ReactNode }) {
  return (
    <label className="check">
      <input type="checkbox" {...rest} />
      <span>{children}</span>
      {hint && <span className="hint">{hint}</span>}
    </label>
  );
}

export function Switch({ children, hint, ...rest }: InputHTMLAttributes<HTMLInputElement> & { hint?: ReactNode }) {
  return (
    <label className="switch">
      <input type="checkbox" role="switch" {...rest} />
      <span>{children}</span>
      {hint && <span className="hint">{hint}</span>}
    </label>
  );
}

type SliderProps = { value: number; min?: number; max?: number; step?: number; label: string; live?: number; text?: string; disabled?: boolean; onChange?: (v: number) => void };

/** A scale with a cap. `live` draws the red needle: the level measured right now. */
export function Slider({ value, min = 0, max = 100, step = 1, label, live, text, disabled, onChange }: SliderProps) {
  const at = (v: number) => Math.max(0, Math.min(1, (v - min) / (max - min)));
  const steps = Math.round((max - min) / step);
  return (
    <span className="slider" data-off={disabled || undefined} style={{ "--n": at(value), "--live": live === undefined ? 0 : at(live) } as CSSProperties}>
      <span className="ticks" aria-hidden="true">
        {Array.from({ length: steps <= 20 ? steps + 1 : 21 }, (_, i) => (
          <i key={i} />
        ))}
      </span>
      <span className="rail" />
      {live === undefined && !disabled && <span className="rail on" />}
      <input type="range" min={min} max={max} step={step} value={value} disabled={disabled} aria-label={label} aria-valuetext={text} onChange={(e) => onChange?.(Number(e.target.value))} />
      {live !== undefined && <span className="live" aria-hidden="true" />}
    </span>
  );
}

/** A slider with its name and value above it, for the settings. */
export function SliderField({ hint, width = 320, ...rest }: SliderProps & { hint?: ReactNode; width?: number }) {
  return (
    <div className="field" style={{ width }}>
      <span className="lab slider-lab">
        <span>{rest.label}</span>
        <span className="val">{rest.text ?? num(rest.value)}</span>
      </span>
      <Slider {...rest} />
      {hint && <p className="hint">{hint}</p>}
    </div>
  );
}

// ---------- data ----------

export function Tag({ children, plain }: { children: ReactNode; plain?: boolean }) {
  return <span className={cls("tag", plain && "plain")}>{children}</span>;
}

/** Strength over the noise floor: one mark per 5 dB. */
export function Meter({ db }: { db: number }) {
  return (
    <span className="meter" role="img" aria-label={tr("{db} dB above noise", { db: num(db) })}>
      {Array.from({ length: 12 }, (_, i) => (
        <i key={i} className={db >= (i + 1) * 5 - 2.5 ? "on" : undefined} />
      ))}
    </span>
  );
}

/** A small line of values in dB, oldest on the left; nothing under three of them. */
export function Trend({ values }: { values: number[] }) {
  if (values.length < 3) return null;
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const mid = (lo + hi) / 2;
  const span = Math.max(hi - lo, 6);
  const [w, h] = [72, 14];
  const pts = values.map((v, i) => [(i / (values.length - 1)) * (w - 3) + 1.5, h - 1.5 - ((v - mid) / span + 0.5) * (h - 3)]);
  const last = pts[pts.length - 1];
  return (
    <svg className="trend" width={w} height={h} viewBox={`0 0 ${w} ${h}`} role="img" aria-label={tr("{lo} to {hi} dB over the last {n} checks", { lo: num(lo), hi: num(hi), n: values.length })}>
      <polyline points={pts.map((p) => p.join(",")).join(" ")} />
      <circle cx={last[0]} cy={last[1]} r={2} />
    </svg>
  );
}

/** Names on the left, values on the right; rows without a value are left out. */
export function Facts({ rows }: { rows: ([string, ReactNode] | null | false | undefined)[] }) {
  const shown = rows.filter((r): r is [string, ReactNode] => !!r && r[1] !== null && r[1] !== undefined && r[1] !== "");
  if (!shown.length) return null;
  return (
    <dl className="facts">
      {shown.map(([k, v]) => (
        <Fragment key={k}>
          <dt>{k}</dt>
          <dd>{v}</dd>
        </Fragment>
      ))}
    </dl>
  );
}

export function More({ title, children, open, id }: { title: ReactNode; children: ReactNode; open?: boolean; id?: string }) {
  return (
    <details className="more" open={open} id={id}>
      <summary>
        <Icon name="right" />
        {title}
      </summary>
      <div>{children}</div>
    </details>
  );
}

/** Something to know now, with what to do about it. `fault`: something does not work. */
export function Notice({ title, children, action, fault }: { title: ReactNode; children?: ReactNode; action?: ReactNode; fault?: boolean }) {
  return (
    <div className="notice" role={fault ? "alert" : "status"}>
      <span className={cls("sign", fault && "hatch")} aria-hidden="true" />
      <div className="txt">
        <strong>{title}</strong>
        {children && <div className="muted">{children}</div>}
      </div>
      {action && <div className="act">{action}</div>}
    </div>
  );
}

/** `kind`: a glyph, unless the page above already has it. */
export function Empty({ kind, title, children, action }: { kind?: SignatureKind; title?: string; children: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty">
      {kind && <Signature kind={kind} size={48} />}
      {title && <h3 className="t-heading">{title}</h3>}
      <p className="muted">{children}</p>
      {action}
    </div>
  );
}

export function Progress({ value, label }: { value: number; label: string }) {
  const n = Math.max(0, Math.min(1, value));
  return (
    <div className="progress">
      <div className="rail" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(n * 100)} aria-label={label} style={{ "--n": n } as CSSProperties} />
      <span className="t-small muted">{label}</span>
    </div>
  );
}

/** The title of a page, with its signature on the pages of a service and its main key on the right. */
/** `row`: the children stand at the end of the title's line, as they do beside a signature. */
export function PageHead({ title, kind, ink, size = 52, sub, row, children }: { title: string; kind?: SignatureKind; ink?: Ink; size?: number; sub?: ReactNode; row?: boolean; children?: ReactNode }) {
  return (
    <header className={cls("page-head", (!!kind || row) && "act-head")}>
      {kind && <Signature kind={kind} ink={ink} size={size} />}
      <div>
        <h1 className="t-title">{title}</h1>
        {sub && <div className="muted">{sub}</div>}
      </div>
      {children}
    </header>
  );
}

/** A part of a page: its name on the left, what is in it on the right. */
export function Part({ title, note, id, children, wide }: { title: ReactNode; note?: ReactNode; id?: string; children: ReactNode; wide?: boolean }) {
  return (
    <section className={cls("part", wide && "wide")} id={id}>
      <div className="part-head">
        <h2 className="t-heading">{title}</h2>
        {note && <p className="muted">{note}</p>}
      </div>
      <div className="part-body">{children}</div>
    </section>
  );
}
