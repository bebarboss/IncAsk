// Text input with an @ column picker: typing "@" (optionally followed by part of a name) lists the
// source table's columns; ↑/↓ choose, Enter/Tab or a click inserts "@Column ". The backend reads
// @-mentioned columns' values for the AI (analysis.rs mentioned_columns).
import { useRef, useState } from "react";

export function MentionInput({
  value,
  onChange,
  columns,
  placeholder,
  ariaLabel,
}: {
  value: string;
  onChange: (v: string) => void;
  columns: string[];
  placeholder?: string;
  ariaLabel?: string;
}) {
  const ref = useRef<HTMLInputElement>(null);
  /** start of the "@query" being typed, or null when no list is open */
  const [at, setAt] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);

  const matches = at === null
    ? []
    : columns
        .filter((c) => c.toLowerCase().includes(query.toLowerCase()))
        .sort((a, b) => Number(!a.toLowerCase().startsWith(query.toLowerCase())) - Number(!b.toLowerCase().startsWith(query.toLowerCase())))
        .slice(0, 12);

  const sync = (text: string, caret: number) => {
    const before = text.slice(0, caret);
    const m = before.match(/@([^@\n]{0,40})$/);
    // close the list once the typed part no longer starts any column name
    if (m && columns.some((c) => c.toLowerCase().includes(m[1].toLowerCase()))) {
      setAt(caret - m[0].length);
      setQuery(m[1]);
      setActive(0);
    } else {
      setAt(null);
    }
  };

  const pick = (col: string) => {
    if (at === null) return;
    const caret = ref.current?.selectionStart ?? value.length;
    const next = `${value.slice(0, at)}@${col} ${value.slice(caret)}`;
    onChange(next);
    setAt(null);
    const pos = at + col.length + 2;
    requestAnimationFrame(() => {
      ref.current?.focus();
      ref.current?.setSelectionRange(pos, pos);
    });
  };

  return (
    <div className="mention-wrap">
      <input
        ref={ref}
        className="input"
        value={value}
        placeholder={placeholder}
        aria-label={ariaLabel}
        aria-autocomplete="list"
        aria-expanded={matches.length > 0}
        onChange={(e) => {
          onChange(e.target.value);
          sync(e.target.value, e.target.selectionStart ?? e.target.value.length);
        }}
        onKeyDown={(e) => {
          if (!matches.length) return;
          if (e.key === "ArrowDown") { e.preventDefault(); setActive((i) => (i + 1) % matches.length); }
          else if (e.key === "ArrowUp") { e.preventDefault(); setActive((i) => (i - 1 + matches.length) % matches.length); }
          else if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); pick(matches[active]); }
          else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setAt(null); }
        }}
        onBlur={() => setTimeout(() => setAt(null), 120)}
      />
      {matches.length > 0 && (
        <ul className="mention-list" role="listbox">
          {matches.map((c, i) => (
            <li key={c} role="option" aria-selected={i === active}>
              <button
                type="button"
                className={i === active ? "active" : undefined}
                onMouseDown={(e) => { e.preventDefault(); pick(c); }}
                onMouseEnter={() => setActive(i)}
              >
                @{c}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
