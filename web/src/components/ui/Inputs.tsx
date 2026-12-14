import { forwardRef, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from "react";
import { cn } from "@/lib/utils";
import { InfoTip } from "./InfoTip";

const base =
  "w-full rounded-lg border border-line bg-surface-2 px-3 text-sm text-white placeholder:text-faint outline-none transition focus:border-accent/70 focus:ring-2 focus:ring-accent/25 disabled:opacity-50";

export const TextInput = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement> & { icon?: ReactNode }>(
  function TextInput({ className, icon, ...rest }, ref) {
    if (icon) {
      return (
        <div className={cn("relative", className)}>
          <span className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-faint">{icon}</span>
          <input ref={ref} dir="auto" className={cn(base, "h-9 pl-9")} {...rest} />
        </div>
      );
    }
    return <input ref={ref} dir="auto" className={cn(base, "h-9", className)} {...rest} />;
  },
);

export const TextArea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(function TextArea(
  { className, ...rest },
  ref,
) {
  return <textarea ref={ref} dir="auto" className={cn(base, "min-h-24 py-2", className)} {...rest} />;
});

export const Select = forwardRef<HTMLSelectElement, SelectHTMLAttributes<HTMLSelectElement>>(function Select(
  { className, children, ...rest },
  ref,
) {
  return (
    <select ref={ref} className={cn(base, "h-9 cursor-pointer pr-8", className)} {...rest}>
      {children}
    </select>
  );
});

export function Field({
  label,
  hint,
  children,
  className,
  right,
}: {
  label: ReactNode;
  hint?: ReactNode;
  children: ReactNode;
  className?: string;
  right?: ReactNode;
}) {
  return (
    <label className={cn("block", className)}>
      <span className="mb-1 flex items-center gap-2 text-xs font-medium tracking-wide text-muted uppercase">
        <span className="flex flex-1 items-center gap-1.5">
          {label}
          {typeof hint === "string" && <InfoTip text={hint} />}
        </span>
        {right}
      </span>
      {children}
      {hint && typeof hint !== "string" && <span className="mt-1 block text-xs text-faint">{hint}</span>}
    </label>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: ReactNode;
  description?: ReactNode;
  disabled?: boolean;
}) {
  return (
    <label className={cn("flex cursor-pointer items-start gap-3 py-1", disabled && "cursor-not-allowed opacity-50")}>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className={cn(
          "relative mt-0.5 inline-flex h-5 w-9 shrink-0 rounded-full transition",
          checked ? "bg-accent" : "bg-white/15",
        )}
      >
        <span
          className={cn(
            "absolute top-0.5 size-4 rounded-full bg-white shadow transition-all",
            checked ? "left-[18px]" : "left-0.5",
          )}
        />
      </button>
      <span className="min-w-0">
        <span className="flex items-center gap-1.5 text-sm">
          {label}
          {typeof description === "string" && <InfoTip text={description} />}
        </span>
        {description && typeof description !== "string" && <span className="block text-xs text-muted">{description}</span>}
      </span>
    </label>
  );
}

export function Checkbox({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: ReactNode;
}) {
  return (
    <label className="flex cursor-pointer items-center gap-2 py-0.5 text-sm">
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="size-4 accent-[var(--jm-accent)]"
      />
      <span className="min-w-0 truncate" dir="auto">
        {label}
      </span>
    </label>
  );
}

export function Slider({
  value,
  min = 0,
  max = 1,
  step = 0.01,
  onChange,
  label,
  className,
  onCommit,
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  onChange: (v: number) => void;
  onCommit?: (v: number) => void;
  label: string;
  className?: string;
}) {
  const fill = max > min ? ((value - min) / (max - min)) * 100 : 0;
  return (
    <input
      type="range"
      aria-label={label}
      className={cn("jm-range w-full", className)}
      min={min}
      max={max}
      step={step}
      value={value}
      style={{ ["--fill" as string]: `${fill}%` }}
      onChange={(e) => onChange(Number(e.target.value))}
      onPointerDown={(e) => {
        if (!onCommit) return;
        // Listen on the window: the pointer is often released outside the thin track.
        const el = e.currentTarget;
        window.addEventListener("pointerup", () => onCommit(Number(el.value)), { once: true });
      }}
      onKeyUp={(e) => onCommit?.(Number((e.target as HTMLInputElement).value))}
    />
  );
}
