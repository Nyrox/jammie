import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { Link } from "react-router";
import { cn } from "@/lib/utils";

type Variant = "primary" | "secondary" | "ghost" | "danger" | "outline";
type Size = "sm" | "md" | "lg";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
  icon?: ReactNode;
  loading?: boolean;
}

const variants: Record<Variant, string> = {
  primary: "bg-accent text-accent-fg hover:brightness-110 active:brightness-95 font-semibold",
  secondary: "bg-surface-3 text-white hover:bg-[#2e2b3b]",
  ghost: "bg-transparent text-white/85 hover:bg-white/8 hover:text-white",
  danger: "bg-red-500/90 text-white hover:bg-red-500",
  outline: "border border-line text-white/90 hover:bg-white/5",
};
const sizes: Record<Size, string> = {
  sm: "h-8 px-3 text-sm gap-1.5 rounded-lg",
  md: "h-9 px-4 text-sm gap-2 rounded-lg",
  lg: "h-11 px-6 text-base gap-2 rounded-full",
};

/** Classes for something that should look like a `Button` (e.g. a link). */
export function buttonClass(variant: Variant = "secondary", size: Size = "md", className?: string): string {
  return cn(
    "inline-flex shrink-0 items-center justify-center whitespace-nowrap transition select-none disabled:cursor-not-allowed disabled:opacity-50",
    variants[variant],
    sizes[size],
    className,
  );
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "secondary", size = "md", icon, loading, className, children, disabled, type = "button", ...rest },
  ref,
) {
  return (
    <button ref={ref} type={type} disabled={disabled || loading} className={buttonClass(variant, size, className)} {...rest}>
      {loading ? <Spinner className="size-4" /> : icon}
      {children}
    </button>
  );
});

type LinkButtonProps = { variant?: Variant; size?: Size; icon?: ReactNode; className?: string; children?: ReactNode } & (
  | { to: string; href?: never }
  | { href: string; to?: never }
);

/**
 * Navigation styled as a button. Use instead of wrapping a `<Button>` in a `<Link>` (nested
 * interactive elements: two tab stops, invalid HTML). `href` opens externally in a new tab.
 */
export function LinkButton({ variant = "secondary", size = "md", icon, className, children, to, href }: LinkButtonProps) {
  const cls = buttonClass(variant, size, className);
  if (href)
    return (
      <a href={href} target="_blank" rel="noreferrer noopener" className={cls}>
        {icon}
        {children}
      </a>
    );
  return (
    <Link to={to!} className={cls}>
      {icon}
      {children}
    </Link>
  );
}

export interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  label: string;
  size?: "sm" | "md" | "lg";
  active?: boolean;
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { label, size = "md", active, className, children, type = "button", ...rest },
  ref,
) {
  const s = size === "sm" ? "size-7" : size === "lg" ? "size-11" : "size-9";
  return (
    <button
      ref={ref}
      type={type}
      aria-label={label}
      title={label}
      className={cn(
        "inline-flex shrink-0 items-center justify-center rounded-full transition disabled:opacity-40",
        active ? "text-accent" : "text-white/70 enabled:hover:text-white",
        "enabled:hover:bg-white/8",
        s,
        className,
      )}
      {...rest}
    >
      {children}
    </button>
  );
});

/** An `IconButton` that navigates: `to` inside the app, `href` opens in a new tab. */
export function IconLinkButton({ label, size = "md", to, href, children }: { label: string; size?: "sm" | "md" | "lg"; to?: string; href?: string; children: ReactNode }) {
  const cls = cn(
    "inline-flex shrink-0 items-center justify-center rounded-full text-white/70 transition hover:bg-white/8 hover:text-white",
    size === "sm" ? "size-7" : size === "lg" ? "size-11" : "size-9",
  );
  if (href)
    return (
      <a href={href} target="_blank" rel="noreferrer noopener" aria-label={label} title={label} className={cls}>
        {children}
      </a>
    );
  return (
    <Link to={to!} aria-label={label} title={label} className={cls}>
      {children}
    </Link>
  );
}

export function Spinner({ className }: { className?: string }) {
  return (
    <svg className={cn("animate-spin", className ?? "size-5")} viewBox="0 0 24 24" fill="none" aria-hidden>
      <circle cx="12" cy="12" r="9" stroke="currentColor" strokeOpacity="0.25" strokeWidth="3" />
      <path d="M21 12a9 9 0 0 0-9-9" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
    </svg>
  );
}
