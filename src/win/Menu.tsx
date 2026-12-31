// Win32-style menus: menu bar with access keys (Alt), dropdown and context menus with
// keyboard navigation, check/radio items, shortcuts and submenus.

import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { G, Glyph } from "./Glyph";
import { menuGlyph } from "./glyphMaps";
import { setState, useApp } from "../lib/store";

export type MenuItem =
  | { separator: true }
  | {
      separator?: false;
      /** Use & before the access key, e.g. "E&xit". */
      label: string;
      /** Its icon, if not the usual one for the label (glyphMaps.ts). A check mark replaces it. */
      glyph?: string;
      shortcut?: string;
      onClick?: () => void;
      disabled?: boolean;
      checked?: boolean;
      radio?: boolean;
      submenu?: MenuItem[];
      /** Explains a disabled item. */
      title?: string;
    };

type Actionable = Exclude<MenuItem, { separator: true }>;
const isAction = (m: MenuItem): m is Actionable => !m.separator;

export function AccessLabel({ label }: { label: string }) {
  const i = label.indexOf("&");
  if (i < 0 || i === label.length - 1) return <>{label}</>;
  return (
    <>
      {label.slice(0, i)}
      <span className="access-key">{label[i + 1]}</span>
      {label.slice(i + 2)}
    </>
  );
}

const accessKey = (label: string) => {
  const i = label.indexOf("&");
  return i >= 0 ? label[i + 1]?.toLowerCase() : undefined;
};
const plain = (label: string) => label.replace("&", "");

function MenuGlyph({ item }: { item: Actionable }) {
  const g = item.glyph ?? menuGlyph(item.label);
  return g ? <Glyph g={g} size={14} style={{ color: item.disabled ? undefined : "var(--text-2)" }} /> : null;
}

interface PopupProps {
  items: MenuItem[];
  x: number;
  y: number;
  /** Close the whole menu chain. */
  onClose: () => void;
  /** Left arrow in a top-level dropdown (switch menus) or in a submenu (close it). */
  onLeft?: () => void;
  onRight?: () => void;
  /** Right edge of the parent item, so a submenu can flip to the left. */
  flipX?: number;
  autoFocus?: boolean;
}

export function MenuPopup({ items, x, y, onClose, onLeft, onRight, flipX, autoFocus = true }: PopupProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });
  const [active, setActive] = useState(-1);
  const [sub, setSub] = useState<number | null>(null);
  const itemRefs = useRef<(HTMLDivElement | null)[]>([]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    let nx = x;
    let ny = y;
    if (nx + r.width > window.innerWidth - 4) nx = flipX != null ? flipX - r.width : window.innerWidth - r.width - 4;
    if (ny + r.height > window.innerHeight - 4) ny = Math.max(4, window.innerHeight - r.height - 4);
    setPos({ x: Math.max(4, nx), y: ny });
    if (autoFocus) el.focus();
  }, [x, y, flipX, autoFocus]);

  const move = (dir: 1 | -1, from = active) => {
    for (let n = 1; n <= items.length; n++) {
      const i = (from + dir * n + items.length * 2) % items.length;
      const it = items[i];
      if (isAction(it) && !it.disabled) return setActive(i);
    }
  };

  const activate = (i: number) => {
    const it = items[i];
    if (!isAction(it) || it.disabled) return;
    if (it.submenu) {
      setSub(i);
      return;
    }
    onClose();
    if (it.onClick) window.setTimeout(it.onClick, 0);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (sub != null) return; // the open submenu handles keys
    switch (e.key) {
      case "ArrowDown":
        move(1);
        break;
      case "ArrowUp":
        move(-1, active < 0 ? 0 : active);
        break;
      case "Home":
        move(1, -1);
        break;
      case "End":
        move(-1, items.length);
        break;
      case "Enter":
      case " ":
        if (active >= 0) activate(active);
        break;
      case "ArrowRight": {
        const it = items[active];
        if (it && isAction(it) && it.submenu && !it.disabled) setSub(active);
        else onRight?.();
        break;
      }
      case "ArrowLeft":
        onLeft?.();
        break;
      case "Escape":
        if (onLeft && flipX != null) onLeft();
        else onClose();
        break;
      default: {
        const k = e.key.toLowerCase();
        const i = items.findIndex((m) => isAction(m) && !m.disabled && (accessKey(m.label) === k || (!m.label.includes("&") && m.label[0]?.toLowerCase() === k)));
        if (i >= 0) activate(i);
        else return;
      }
    }
    e.preventDefault();
    e.stopPropagation();
  };

  const subItem = sub != null ? items[sub] : null;
  const subRect = sub != null ? itemRefs.current[sub]?.getBoundingClientRect() : null;

  return (
    <>
      <div
        ref={ref}
        className="menu"
        role="menu"
        tabIndex={-1}
        style={{ left: pos.x, top: pos.y }}
        onKeyDown={onKeyDown}
        onContextMenu={(e) => e.preventDefault()}
        data-menu
      >
        {items.map((it, i) =>
          !isAction(it) ? (
            <div key={i} className="menu-sep" role="separator" />
          ) : (
            <div
              key={i}
              ref={(el) => {
                itemRefs.current[i] = el;
              }}
              role={it.radio ? "menuitemradio" : it.checked !== undefined ? "menuitemcheckbox" : "menuitem"}
              aria-checked={it.checked}
              aria-disabled={it.disabled || undefined}
              aria-haspopup={it.submenu ? "menu" : undefined}
              title={it.disabled ? it.title : undefined}
              className={`menu-item ${i === active ? "active" : ""}`}
              onMouseEnter={() => {
                setActive(i);
                setSub(it.submenu && !it.disabled ? i : null);
              }}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => activate(i)}
            >
              <span className="flex justify-center">
                {!it.checked && <MenuGlyph item={it} />}
                {it.checked && <Glyph g={it.radio ? "" : G.check} size={it.radio ? 6 : 12} />}
              </span>
              <span>
                <AccessLabel label={it.label} />
              </span>
              <span className="shortcut">{it.shortcut}</span>
              <span className="flex justify-end">{it.submenu && <Glyph g={G.chevronRight} size={9} />}</span>
            </div>
          ),
        )}
      </div>
      {subItem && isAction(subItem) && subItem.submenu && subRect && (
        <MenuPopup
          items={subItem.submenu}
          x={subRect.right + 2}
          y={subRect.top - 5}
          flipX={subRect.left - 2}
          onClose={onClose}
          onLeft={() => {
            setSub(null);
            ref.current?.focus();
          }}
        />
      )}
    </>
  );
}

/** Close menus when clicking outside them or when the window loses focus. */
function useDismiss(open: boolean, close: () => void, ignore?: React.RefObject<HTMLElement | null>) {
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Element;
      if (t.closest("[data-menu]") || (ignore?.current && ignore.current.contains(t))) return;
      close();
    };
    const onBlur = () => close();
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("blur", onBlur);
    window.addEventListener("resize", onBlur);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("resize", onBlur);
    };
  }, [open, close, ignore]);
}

export interface TopMenu {
  label: string;
  items: MenuItem[];
}

export function MenuBar({ menus, disabled }: { menus: TopMenu[]; disabled?: boolean }) {
  const barRef = useRef<HTMLDivElement>(null);
  const btnRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const [open, setOpen] = useState<number | null>(null);
  const [kbd, setKbd] = useState<number | null>(null);
  const [showKeys, setShowKeys] = useState(false);
  const altAlone = useRef(false);

  const closeAll = () => {
    setOpen(null);
    setKbd(null);
    setShowKeys(false);
  };
  useDismiss(open != null, closeAll, barRef);

  useEffect(() => {
    if (disabled) return;
    const down = (e: KeyboardEvent) => {
      if (e.key === "Alt") {
        altAlone.current = !e.repeat;
        setShowKeys(true);
        e.preventDefault();
        return;
      }
      altAlone.current = false;
      if (e.altKey && !e.ctrlKey && e.key.length === 1) {
        const i = menus.findIndex((m) => accessKey(m.label) === e.key.toLowerCase());
        if (i >= 0) {
          e.preventDefault();
          setOpen(i);
          setKbd(i);
        }
        return;
      }
      if (kbd != null && open == null) {
        const n = menus.length;
        if (e.key === "ArrowRight") setKbd((kbd + 1) % n);
        else if (e.key === "ArrowLeft") setKbd((kbd - 1 + n) % n);
        else if (e.key === "Enter" || e.key === "ArrowDown" || e.key === " ") setOpen(kbd);
        else if (e.key === "Escape") closeAll();
        else {
          const i = menus.findIndex((m) => accessKey(m.label) === e.key.toLowerCase());
          if (i >= 0) setOpen(i);
          else return;
        }
        e.preventDefault();
      }
    };
    const up = (e: KeyboardEvent) => {
      if (e.key === "Alt") {
        e.preventDefault();
        if (altAlone.current) {
          if (kbd != null || open != null) closeAll();
          else setKbd(0);
        } else if (open == null && kbd == null) {
          setShowKeys(false);
        }
        altAlone.current = false;
      }
    };
    const blur = () => {
      altAlone.current = false;
      setShowKeys(false);
      setKbd(null);
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
    };
  }, [menus, kbd, open, disabled]);

  const rect = open != null ? btnRefs.current[open]?.getBoundingClientRect() : null;

  return (
    <div ref={barRef} className={`menubar ${showKeys ? "show-access-keys" : ""}`} role="menubar">
      {menus.map((m, i) => (
        <button
          key={m.label}
          ref={(el) => {
            btnRefs.current[i] = el;
          }}
          type="button"
          role="menuitem"
          aria-haspopup="menu"
          aria-expanded={open === i}
          tabIndex={-1}
          className={`menubar-item ${kbd === i && open == null ? "kbd-focus" : ""}`}
          onMouseDown={(e) => {
            e.preventDefault();
            setOpen(open === i ? null : i);
            setKbd(null);
          }}
          onMouseEnter={() => open != null && open !== i && setOpen(i)}
        >
          <AccessLabel label={m.label} />
        </button>
      ))}
      {open != null && rect && (
        <MenuPopup
          key={open}
          items={menus[open].items}
          x={rect.left}
          y={rect.bottom + 1}
          onClose={closeAll}
          onLeft={() => setOpen((open - 1 + menus.length) % menus.length)}
          onRight={() => setOpen((open + 1) % menus.length)}
        />
      )}
    </div>
  );
}

/** Renders the context menu requested through the store. */
export function ContextMenuHost() {
  const cm = useApp((s) => s.contextMenu);
  const close = () => setState({ contextMenu: null });
  useDismiss(cm != null, close);
  if (!cm) return null;
  return (
    <Fragment>
      <MenuPopup key={`${cm.x},${cm.y}`} items={cm.items} x={cm.x} y={cm.y} onClose={close} />
    </Fragment>
  );
}

export { plain as plainLabel };

/** A toolbar button that drops down a menu (Win32 "menu button"). */
export function MenuButton({ glyph, label, items, disabled }: { glyph?: string; label: string; items: MenuItem[]; disabled?: boolean }) {
  const ref = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  useDismiss(open, close, ref);
  const r = open ? ref.current?.getBoundingClientRect() : null;
  return (
    <>
      <button
        ref={ref}
        type="button"
        className="tb-btn"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-pressed={open}
        disabled={disabled}
        onClick={() => setOpen(!open)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown") {
            setOpen(true);
            e.preventDefault();
          }
        }}
      >
        {glyph && <Glyph g={glyph} />}
        <span>{label}</span>
        <Glyph g={G.chevronDown} size={8} />
      </button>
      {open && r && <MenuPopup items={items} x={r.left} y={r.bottom + 2} onClose={close} />}
    </>
  );
}
