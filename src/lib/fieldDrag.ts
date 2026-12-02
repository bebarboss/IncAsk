// Pointer-based drag and drop (Data pane → Build zones, pivot chips, result columns). Pointer-based on purpose: in the
// Tauri window the native file drop (used to import CSV/Excel) swallows HTML5 drag and drop on
// Windows, so dragstart/drop never reach the page.
import type React from "react";

export const FIELD_DROP_EVENT = "incask:field-drop";
export type FieldDropDetail = { zone: string; tableId: string; column: string };

const THRESHOLD = 5;

/**
 * Generic pointer drag: after a few pixels of movement a ghost labelled `label` follows the
 * pointer, the element matching `target` under it is outlined, and on release `onDrop` gets it.
 * A plain click (no movement) is left alone; the click that ends a drag is swallowed.
 * Presses on inputs, resize handles and [data-no-drag] elements never start a drag.
 */
export function beginPointerDrag(
  e: React.PointerEvent<HTMLElement>,
  label: string,
  target: string,
  onDrop: (el: HTMLElement) => void,
  /** true = the press may start on an input too (a checkbox row that is also the drag handle) */
  anyTarget = false,
) {
  if (e.button !== 0) return;
  if (!anyTarget && (e.target as HTMLElement).closest("input, textarea, select, [role=separator], [data-no-drag]")) return;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let ghost: HTMLDivElement | null = null;
  let over: HTMLElement | null = null;

  const targetAt = (x: number, y: number) =>
    (document.elementFromPoint(x, y) as HTMLElement | null)?.closest<HTMLElement>(target) ?? null;

  const move = (ev: PointerEvent) => {
    if (!ghost) {
      if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < THRESHOLD) return;
      ghost = document.createElement("div");
      ghost.className = "field-drag-ghost";
      ghost.textContent = label;
      document.body.appendChild(ghost);
      document.body.classList.add("field-dragging");
      window.getSelection()?.removeAllRanges();
    }
    ghost.style.transform = `translate(${ev.clientX + 12}px, ${ev.clientY + 10}px)`;
    const z = targetAt(ev.clientX, ev.clientY);
    if (z !== over) {
      over?.classList.remove("drop-over");
      z?.classList.add("drop-over");
      over = z;
    }
  };

  const end = (ev: PointerEvent, cancelled: boolean) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    if (!ghost) return;
    ghost.remove();
    document.body.classList.remove("field-dragging");
    over?.classList.remove("drop-over");
    const swallow = (c: MouseEvent) => { c.stopPropagation(); c.preventDefault(); };
    window.addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
    const el = cancelled ? null : targetAt(ev.clientX, ev.clientY);
    if (el) onDrop(el);
  };
  const onUp = (ev: PointerEvent) => end(ev, false);
  const onCancel = (ev: PointerEvent) => end(ev, true);

  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onCancel);
}

/** Call from onPointerDown on a Data-pane field row; drop targets carry data-field-zone="<zone id>". */
export function beginFieldDrag(e: React.PointerEvent<HTMLElement>, field: { tableId: string; column: string }) {
  beginPointerDrag(
    e,
    field.column,
    "[data-field-zone]",
    (el) => {
      const zone = el.dataset.fieldZone;
      if (zone) window.dispatchEvent(new CustomEvent<FieldDropDetail>(FIELD_DROP_EVENT, { detail: { zone, ...field } }));
    },
    true,
  );
}
