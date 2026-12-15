import { useEffect, useState } from "react";

const MB = 1024 * 1024;
const PRESETS: [number, string][] = [
  [0, "No limit"],
  [MB / 2, "512 KB/s"],
  [MB, "1 MB/s"],
  [5 * MB, "5 MB/s"],
  [20 * MB, "20 MB/s"],
];

/** Presets plus any other speed in MB/s. */
export function SpeedLimit({
  value,
  onChange,
  label,
}: {
  value: number;
  onChange: (bytesPerSec: number) => void;
  label: string;
}) {
  const shown = value ? String(+(value / MB).toFixed(2)) : "";
  const [text, setText] = useState(shown);
  useEffect(() => setText(shown), [shown]);
  const commit = () => {
    const n = parseFloat(text.replace(",", "."));
    const next = n > 0 ? Math.round(n * MB) : 0;
    if (text !== shown) onChange(next);
  };

  return (
    <div role="group" aria-label={label} className="flex flex-wrap items-center gap-1">
      {PRESETS.map(([rate, name]) => (
        <button
          key={rate}
          aria-pressed={value === rate}
          onClick={() => onChange(rate)}
          className={`rounded-md px-2 py-1 text-xs ${
            value === rate ? "bg-brand-500 text-white" : "bg-ink-800 text-ink-200 hover:bg-ink-750"
          }`}
        >
          {name}
        </button>
      ))}
      <label className="flex items-center gap-1 text-xs text-ink-400">
        <input
          value={text}
          inputMode="decimal"
          placeholder="Other"
          onChange={(e) => setText(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => e.key === "Enter" && commit()}
          className="w-14 rounded-md border border-ink-700 bg-ink-900 px-1.5 py-0.5 text-right text-xs text-ink-100 outline-none placeholder:text-ink-500 focus:border-brand-500"
        />
        MB/s
      </label>
    </div>
  );
}
