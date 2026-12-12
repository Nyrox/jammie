import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check } from "lucide-react";
import { useUi, type MenuItem } from "@/stores/ui";
import { cn } from "@/lib/utils";

/** Root-level context menu driven by `useUi().menu`. Keyboard: arrows, Home/End, Enter, Esc. */
export function ContextMenuRoot() {
  const menu = useUi((s) => s.menu);
  const close = useUi((s) => s.closeMenu);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [active, setActive] = useState(-1);
  const opener = useRef<HTMLElement | null>(null);

  const items = menu?.items ?? [];
  const selectable = items.map((it, i) => (!it.separator && !it.disabled ? i : -1)).filter((i) => i >= 0);

  useLayoutEffect(() => {
    if (!menu || !ref.current) {
      setPos(null);
      // Give focus back to whatever opened the menu (keyboard users land where they were).
      const el = opener.current;
      opener.current = null;
      if (el?.isConnected && (document.activeElement === document.body || document.activeElement === null)) el.focus({ preventScroll: true });
      return;
    }
    if (!opener.current && document.activeElement instanceof HTMLElement && !ref.current.contains(document.activeElement)) {
      opener.current = document.activeElement;
    }
    const r = ref.current.getBoundingClientRect();
    const left = Math.min(menu.x, window.innerWidth - r.width - 8);
    const top = menu.y + r.height > window.innerHeight - 8 ? Math.max(8, menu.y - r.height) : menu.y;
    setPos({ left: Math.max(8, left), top });
    setActive(-1);
  }, [menu]);

  // Focus only once positioned: while measuring, the menu is `visibility: hidden`, and hidden
  // elements can't take focus (Esc/arrows would then go to the page instead of the menu).
  useLayoutEffect(() => {
    if (pos) ref.current?.focus({ preventScroll: true });
  }, [pos]);

  useEffect(() => {
    if (!menu) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    const onClose = () => close();
    // The menu is pinned to where it was opened; once the content under it scrolls away it
    // would point at the wrong thing.
    const onScroll = (e: Event) => {
      if (ref.current && e.target instanceof Node && ref.current.contains(e.target)) return;
      close();
    };
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  }, [menu, close]);

  if (!menu) return null;

  const onKey = (e: React.KeyboardEvent) => {
    const idx = selectable.indexOf(active);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive(selectable[(idx + 1) % selectable.length] ?? -1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive(selectable[(idx - 1 + selectable.length) % selectable.length] ?? -1);
    } else if (e.key === "Home") {
      e.preventDefault();
      setActive(selectable[0] ?? -1);
    } else if (e.key === "End") {
      e.preventDefault();
      setActive(selectable[selectable.length - 1] ?? -1);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      const it = items[active];
      if (it && !it.disabled) {
        close();
        it.onSelect?.();
      }
    } else if (e.key === "Escape" || e.key === "Tab") {
      e.preventDefault();
      close();
    }
  };

  return createPortal(
    <div
      ref={ref}
      role="menu"
      tabIndex={-1}
      aria-label={menu.title ?? "Actions"}
      onKeyDown={onKey}
      onContextMenu={(e) => e.preventDefault()}
      style={{ left: pos?.left ?? menu.x, top: pos?.top ?? menu.y, visibility: pos ? "visible" : "hidden" }}
      className="fixed z-[60] max-h-[80vh] min-w-56 overflow-y-auto rounded-xl border border-line bg-surface-2/95 p-1 shadow-2xl backdrop-blur outline-none"
    >
      {menu.title && (
        <div dir="auto" className="truncate px-3 pt-1.5 pb-1 text-xs font-medium text-muted">
          {menu.title}
        </div>
      )}
      {items.map((it: MenuItem, i) =>
        it.separator ? (
          <div key={`sep-${i}`} role="separator" className="my-1 h-px bg-line" />
        ) : (
          <button
            key={it.key ?? `${it.label}-${i}`}
            type="button"
            role="menuitem"
            disabled={it.disabled}
            onMouseEnter={() => setActive(i)}
            onClick={() => {
              close();
              it.onSelect?.();
            }}
            className={cn(
              "flex w-full items-center gap-3 rounded-lg px-3 py-1.5 text-left text-sm disabled:opacity-40",
              i === active ? "bg-white/10" : "",
              it.danger ? "text-red-400" : "text-white/90",
            )}
          >
            <span className="flex size-4 items-center justify-center text-white/60">
              {it.checked ? <Check className="size-4 text-accent" /> : it.icon}
            </span>
            <span className="flex-1 truncate">{it.label}</span>
            {it.hint && <span className="text-xs text-faint">{it.hint}</span>}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}

/** Open a menu at the pointer (right click) or under a button ("…" click). */
export function openMenuAt(e: React.MouseEvent, items: MenuItem[], title?: string): void {
  e.preventDefault();
  e.stopPropagation();
  let x = e.clientX;
  let y = e.clientY;
  if (e.type === "click" && e.currentTarget instanceof HTMLElement && e.detail === 0) {
    const r = e.currentTarget.getBoundingClientRect();
    x = r.left;
    y = r.bottom + 4;
  } else if (e.type === "click" && e.currentTarget instanceof HTMLElement) {
    const r = e.currentTarget.getBoundingClientRect();
    x = r.right - 220;
    y = r.bottom + 4;
  }
  useUi.getState().openMenu({ x, y, items, title });
}
