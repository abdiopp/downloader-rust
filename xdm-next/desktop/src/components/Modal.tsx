import { useEffect, useRef } from "react";
import { ArrowLeft, X } from "lucide-react";

/** A dialog over the window. Escape or a click outside closes it. */
export function Shell({
  onClose,
  width = 600,
  children,
}: {
  onClose: () => void;
  width?: number;
  children: React.ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    if (!box.current!.contains(document.activeElement)) box.current!.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close.current();
      if (e.key !== "Tab") return;
      // Keep the keyboard inside the dialog.
      const all = box.current!.querySelectorAll<HTMLElement>(
        "button:not(:disabled), input:not(:disabled), textarea, select"
      );
      const [first, last] = [all[0], all[all.length - 1]];
      const at = document.activeElement;
      if (e.shiftKey && (at === first || at === box.current)) {
        e.preventDefault();
        last?.focus();
      } else if (!e.shiftKey && at === last) {
        e.preventDefault();
        first?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      before?.focus?.();
    };
  }, []);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        ref={box}
        tabIndex={-1}
        role="dialog"
        aria-modal
        style={{ width: `min(${width}px, 92vw)` }}
        className="flex max-h-[88vh] animate-fade-in flex-col overflow-hidden rounded-xl border border-ink-700 bg-ink-850 shadow-panel outline-none"
      >
        {children}
      </div>
    </div>
  );
}

export function Header({
  title,
  icon,
  onBack,
  onClose,
}: {
  title: string;
  icon?: React.ReactNode;
  onBack?: () => void;
  onClose: () => void;
}) {
  return (
    <div className="flex items-center justify-between border-b border-ink-700 px-5 py-3.5">
      <h2 className="flex items-center gap-2 text-sm font-semibold text-ink-100">
        {onBack ? (
          <button
            onClick={onBack}
            aria-label="Back"
            className="grid h-6 w-6 place-items-center rounded-md text-ink-400 hover:bg-ink-750 hover:text-ink-100"
          >
            <ArrowLeft size={15} />
          </button>
        ) : (
          icon
        )}
        {title}
      </h2>
      <button
        onClick={onClose}
        aria-label="Close"
        className="grid h-7 w-7 place-items-center rounded-lg text-ink-400 hover:bg-ink-750 hover:text-ink-100"
      >
        <X size={16} />
      </button>
    </div>
  );
}

export function Footer({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-end gap-2 border-t border-ink-700 bg-ink-900 px-5 py-3">
      {children}
    </div>
  );
}

export function Button({
  kind = "plain",
  ...props
}: { kind?: "plain" | "main" | "danger" } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  const look = {
    plain: "border border-ink-700 bg-ink-850 text-ink-100 enabled:hover:bg-ink-750",
    main: "bg-brand-500 text-white enabled:hover:bg-brand-600",
    danger: "bg-red-600 text-white enabled:hover:bg-red-700",
  }[kind];
  return (
    <button
      {...props}
      className={`inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-md px-3.5 py-1.5 text-[13px] font-medium transition-colors disabled:opacity-45 ${look} ${props.className ?? ""}`}
    />
  );
}
