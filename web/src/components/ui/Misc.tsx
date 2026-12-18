import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { AlertTriangle, ChevronDown, ChevronLeft, ChevronRight, Heart, Music2, Star, User } from "lucide-react";
import { artUrl, remoteArtUrl, type ArtSize } from "@/api/urls";
import { errorMessage } from "@/api/client";
import { hashColor } from "@/lib/color";
import { cn } from "@/lib/utils";
import { useUi } from "@/stores/ui";
import { InfoTip } from "./InfoTip";
import { Spinner } from "./Button";

export function Tabs<T extends string>({
  tabs,
  value,
  onChange,
  className,
}: {
  tabs: { value: T; label: ReactNode; count?: number }[];
  value: T;
  onChange: (v: T) => void;
  className?: string;
}) {
  return (
    <div role="tablist" className={cn("hide-scrollbar flex gap-1 overflow-x-auto", className)}>
      {tabs.map((t) => (
        <button
          key={t.value}
          role="tab"
          type="button"
          aria-selected={value === t.value}
          onClick={() => onChange(t.value)}
          className={cn(
            "h-8 shrink-0 rounded-full px-3.5 text-sm transition",
            value === t.value ? "bg-white text-black" : "bg-white/8 text-white/80 hover:bg-white/15",
          )}
        >
          {t.label}
          {t.count !== undefined && <span className="ml-1.5 opacity-60">{t.count}</span>}
        </button>
      ))}
    </div>
  );
}

/** 0..10 rating shown as five stars with half steps. Click left/right half of a star. */
export function Rating({
  value,
  onChange,
  size = "md",
  readOnly,
}: {
  value: number | null | undefined;
  onChange?: (v: number | null) => void;
  size?: "sm" | "md";
  readOnly?: boolean;
}) {
  const [hover, setHover] = useState<number | null>(null);
  const shown = hover ?? value ?? 0;
  const px = size === "sm" ? "size-3.5" : "size-4.5";
  return (
    <div
      className="inline-flex items-center"
      role={readOnly ? "img" : "slider"}
      aria-label="Rating"
      aria-valuemin={0}
      aria-valuemax={10}
      aria-valuenow={value ?? 0}
      aria-valuetext={value == null ? "Unrated" : `${value / 2} stars`}
      tabIndex={readOnly ? -1 : 0}
      onMouseLeave={() => setHover(null)}
      onKeyDown={(e) => {
        if (readOnly || !onChange) return;
        if (e.key === "ArrowRight" || e.key === "ArrowUp") {
          e.preventDefault();
          onChange(Math.min(10, (value ?? 0) + 1));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
          e.preventDefault();
          const v = (value ?? 0) - 1;
          onChange(v <= 0 ? null : v);
        } else if (e.key === "Backspace" || e.key === "Delete" || e.key === "0") {
          onChange(null);
        }
      }}
    >
      {[0, 1, 2, 3, 4].map((i) => {
        const full = shown >= (i + 1) * 2;
        const half = !full && shown >= i * 2 + 1;
        return (
          <span
            key={i}
            className={cn("relative", !readOnly && "cursor-pointer")}
            onMouseMove={(e) => {
              if (readOnly) return;
              const r = e.currentTarget.getBoundingClientRect();
              setHover(i * 2 + (e.clientX - r.left < r.width / 2 ? 1 : 2));
            }}
            onClick={(e) => {
              if (readOnly || !onChange) return;
              e.stopPropagation();
              const r = e.currentTarget.getBoundingClientRect();
              const v = i * 2 + (e.clientX - r.left < r.width / 2 ? 1 : 2);
              onChange(v === value ? null : v);
            }}
          >
            <Star className={cn(px, "text-white/20")} />
            {(full || half) && (
              <span className="absolute inset-0 overflow-hidden" style={{ width: full ? "100%" : "50%" }}>
                <Star className={cn(px, hover !== null ? "fill-white text-white" : "fill-amber-400 text-amber-400")} />
              </span>
            )}
          </span>
        );
      })}
    </div>
  );
}

export function LoveButton({
  loved,
  onChange,
  size = "md",
}: {
  loved: boolean;
  onChange: (v: boolean) => void;
  size?: "sm" | "md";
}) {
  return (
    <button
      type="button"
      aria-label={loved ? "Unlove" : "Love"}
      aria-pressed={loved}
      title={loved ? "Loved" : "Love"}
      onClick={(e) => {
        e.stopPropagation();
        onChange(!loved);
      }}
      className={cn(
        "inline-flex items-center justify-center rounded-full transition hover:scale-110",
        loved ? "text-pink-500" : "text-white/40 hover:text-white",
      )}
    >
      <Heart className={cn(size === "sm" ? "size-4" : "size-5", loved && "fill-current")} />
    </button>
  );
}

export function Cover({
  hash,
  url,
  size = 256,
  alt,
  className,
  rounded = "rounded-lg",
  seed,
  icon,
}: {
  hash?: string | null;
  url?: string | null;
  size?: ArtSize;
  alt: string;
  className?: string;
  rounded?: string;
  seed?: string;
  icon?: ReactNode;
}) {
  const [failed, setFailed] = useState(false);
  const src = hash ? artUrl(hash, size) : url ? remoteArtUrl(url) : null;
  if (!src || failed) {
    return (
      <div
        className={cn("flex aspect-square items-center justify-center overflow-hidden text-white/50", rounded, className)}
        style={{ background: `linear-gradient(135deg, ${hashColor(seed ?? alt)}, #1b1a24)` }}
        role="img"
        aria-label={alt}
      >
        {icon ?? <Music2 className="size-1/3" />}
      </div>
    );
  }
  return (
    <img
      src={src}
      alt={alt}
      loading="lazy"
      decoding="async"
      draggable={false}
      onError={() => setFailed(true)}
      className={cn("aspect-square bg-surface-3 object-cover", rounded, className)}
    />
  );
}

export function ArtistImage({
  hash,
  url,
  name,
  size = 256,
  className,
}: {
  hash?: string | null;
  url?: string | null;
  name: string;
  size?: ArtSize;
  className?: string;
}) {
  return (
    <Cover
      hash={hash}
      url={url}
      size={size}
      alt={name}
      seed={name}
      rounded="rounded-full"
      className={className}
      icon={<User className="size-1/3" />}
    />
  );
}

export function Chip({
  children,
  onClick,
  onRemove,
  color,
  active,
  to,
  className,
}: {
  children: ReactNode;
  onClick?: () => void;
  onRemove?: () => void;
  color?: string | null;
  active?: boolean;
  to?: string;
  className?: string;
}) {
  const interactive = !!(to || onClick);
  const cls = cn(
    "inline-flex h-7 max-w-full items-center gap-1.5 rounded-full border px-3 text-xs transition",
    active ? "border-accent bg-accent-soft text-white" : "border-line bg-white/5 text-white/85",
    interactive && !active && "hover:bg-white/10 hover:text-white",
    interactive && active && "hover:brightness-125",
    className,
  );
  const dot = color ? <span className="size-2 shrink-0 rounded-full" style={{ background: color }} /> : null;
  const body = (
    <>
      {dot}
      <span dir="auto" className="truncate">
        {children}
      </span>
      {onRemove && (
        <span
          role="button"
          tabIndex={0}
          aria-label="Remove"
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            onRemove();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " " || e.key === "Delete" || e.key === "Backspace") {
              e.preventDefault();
              e.stopPropagation();
              onRemove();
            }
          }}
          className="-mr-1 rounded-full px-1 text-white/50 hover:bg-white/10 hover:text-white"
        >
          ×
        </span>
      )}
    </>
  );
  if (to)
    return (
      <Link to={to} className={cls}>
        {body}
      </Link>
    );
  if (onClick)
    return (
      <button type="button" onClick={onClick} aria-pressed={active} className={cls}>
        {body}
      </button>
    );
  return <span className={cls}>{body}</span>;
}

export function Badge({ children, className, title }: { children: ReactNode; className?: string; title?: string }) {
  return (
    <span
      title={title}
      className={cn(
        "inline-flex h-5 items-center rounded px-1.5 text-[10px] font-semibold tracking-wide uppercase",
        className ?? "bg-white/10 text-white/70",
      )}
    >
      {children}
    </span>
  );
}

/** A section's "See all" link (its header action). */
export function SeeAll({ to }: { to: string }) {
  return (
    <Link to={to} className="text-xs font-semibold text-muted uppercase hover:text-white">
      See all
    </Link>
  );
}

export function Section({
  title,
  subtitle,
  tip,
  collapseKey,
  action,
  children,
  className,
}: {
  title: ReactNode;
  /** Information (counts, status), not an explanation: that goes in `tip`. */
  subtitle?: ReactNode;
  /** What isn't obvious from the title, on hover. */
  tip?: string;
  /** Click the title to fold the section away; remembered under this key. */
  collapseKey?: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  const collapsed = useUi((s) => (collapseKey ? !!s.collapsed[collapseKey] : false));
  return (
    <section className={cn("mb-8", className)}>
      <div className="mb-3 flex items-end gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
          <h2 className="flex min-w-0 items-center gap-2 text-xl font-bold tracking-tight">
            {collapseKey ? (
              <button
                type="button"
                aria-expanded={!collapsed}
                onClick={() => useUi.getState().toggleCollapsed(collapseKey)}
                className="flex min-w-0 items-center gap-1.5 text-left hover:text-white/80"
              >
                <ChevronDown className={cn("size-5 shrink-0 transition-transform", collapsed && "-rotate-90")} />
                <span className="truncate">{title}</span>
              </button>
            ) : (
              <span className="truncate">{title}</span>
            )}
          </h2>
            {tip && <InfoTip text={tip} />}
          </div>
          {subtitle && <p className="text-sm text-muted">{subtitle}</p>}
        </div>
        {!collapsed && action}
      </div>
      {!collapsed && children}
    </section>
  );
}

/** Horizontal scroller with arrow buttons. */
export function HScroll({ children, className }: { children: ReactNode; className?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [edges, setEdges] = useState({ start: true, end: false });
  const update = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    setEdges({ start: el.scrollLeft <= 1, end: el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 });
  }, []);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [update]);
  const by = (dir: number) => ref.current?.scrollBy({ left: dir * ref.current.clientWidth * 0.8, behavior: "smooth" });
  // Arrows only where there is something to scroll to; a dead arrow that does nothing is confusing.
  const arrow = "absolute top-1/3 hidden size-9 items-center justify-center rounded-full bg-surface-3/90 shadow-lg transition hover:bg-surface-3 hover:text-white";
  return (
    <div className="group/hs relative">
      <div ref={ref} onScroll={update} className={cn("hide-scrollbar -mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2", className)}>
        {children}
      </div>
      {!edges.start && (
        <button type="button" aria-label="Scroll left" onClick={() => by(-1)} className={cn(arrow, "-left-3 group-hover/hs:flex")}>
          <ChevronLeft className="size-5" />
        </button>
      )}
      {!edges.end && (
        <button type="button" aria-label="Scroll right" onClick={() => by(1)} className={cn(arrow, "-right-3 group-hover/hs:flex")}>
          <ChevronRight className="size-5" />
        </button>
      )}
    </div>
  );
}

/** A spinner and label: page-sized, or `compact` inside a section (like `Empty compact`). */
export function Loading({ label = "Loading…", className, compact = false }: { label?: string; className?: string; compact?: boolean }) {
  return (
    <div className={cn("flex items-center justify-center gap-3 text-muted", compact ? "py-6" : "py-16", className)} role="status">
      <Spinner />
      <span className="text-sm">{label}</span>
    </div>
  );
}

export function ErrorState({ error, retry }: { error: unknown; retry?: () => void }) {
  return (
    <div className="flex flex-col items-center justify-center gap-3 py-16 text-center">
      <AlertTriangle className="size-8 text-amber-400" />
      <p className="max-w-md text-sm text-white/80">{errorMessage(error)}</p>
      {retry && (
        <button type="button" onClick={retry} className="text-sm text-accent hover:underline">
          Try again
        </button>
      )}
    </div>
  );
}

export function Empty({
  icon,
  title,
  children,
  action,
  compact,
}: {
  icon?: ReactNode;
  title: ReactNode;
  children?: ReactNode;
  action?: ReactNode;
  /** Inside a section or panel rather than filling a page. */
  compact?: boolean;
}) {
  return (
    <div className={cn("flex flex-col items-center justify-center gap-2 text-center", compact ? "py-6" : "py-16")}>
      {icon && <div className="mb-1 text-white/30">{icon}</div>}
      <h3 className={cn("flex items-center justify-center gap-1.5 font-semibold", compact ? "text-sm text-muted" : "text-lg")}>{title}</h3>
      {children && <div className="max-w-md text-sm text-muted">{children}</div>}
      {action && <div className="mt-3">{action}</div>}
    </div>
  );
}

export function PageHeader({
  title,
  subtitle,
  tip,
  actions,
  children,
}: {
  title: ReactNode;
  /** Information (counts, status), not an explanation: that goes in `tip`. */
  subtitle?: ReactNode;
  /** What isn't obvious from the title, on hover. */
  tip?: string;
  actions?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <header className="mb-6">
      <div className="flex flex-wrap items-end gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <h1 className="flex items-center gap-2 text-3xl font-extrabold tracking-tight">{title}</h1>
            {tip && <InfoTip text={tip} />}
          </div>
          {subtitle && <p className="mt-1 text-sm text-muted">{subtitle}</p>}
        </div>
        {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
      </div>
      {children && <div className="mt-4">{children}</div>}
    </header>
  );
}

export function ProgressBar({ value, className }: { value: number; className?: string }) {
  return (
    <div className={cn("h-1.5 w-full overflow-hidden rounded-full bg-white/10", className)}>
      <div
        className="h-full rounded-full bg-accent transition-[width] duration-300"
        style={{ width: `${Math.max(0, Math.min(1, value)) * 100}%` }}
      />
    </div>
  );
}
