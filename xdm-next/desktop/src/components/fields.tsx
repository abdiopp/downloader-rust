import { useEffect, useState } from "react";

const BOX =
  "rounded-lg border border-ink-700 bg-ink-900 px-3 py-1.5 text-sm text-ink-100 placeholder:text-ink-500 outline-none focus:border-brand-500/60";

/** A row of mutually exclusive options. */
export function Choice<T extends string | number>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: [T, string][];
  onChange: (v: T) => void;
}) {
  return (
    <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
      {options.map(([v, label]) => (
        <button
          key={v}
          aria-pressed={v === value}
          onClick={() => onChange(v)}
          className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
            v === value ? "bg-brand-500 text-white" : "text-ink-300 hover:bg-ink-750"
          }`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

/** A text box that reports its value when editing ends, not per keystroke. */
export function TextField({
  value,
  placeholder,
  multiline,
  className = "w-56",
  onCommit,
}: {
  value: string;
  placeholder?: string;
  multiline?: boolean;
  className?: string;
  onCommit: (v: string) => void;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const props = {
    value: text,
    placeholder,
    "aria-label": placeholder,
    spellCheck: false,
    className: `${BOX} ${className}`,
    onBlur: () => text !== value && onCommit(text),
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      setText(e.target.value),
  };
  return multiline ? (
    <textarea rows={3} {...props} />
  ) : (
    <input {...props} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
  );
}
