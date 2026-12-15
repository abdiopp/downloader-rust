/** @type {import('tailwindcss').Config} */

// Colours are CSS variables (see styles.css), so light and dark share classes.
// In `ink`, high numbers are surfaces and low numbers are text, in both themes.
const v = (name) => `rgb(var(--${name}) / <alpha-value>)`;
const scale = (name, steps) => Object.fromEntries(steps.map((s) => [s, v(`${name}-${s}`)]));

export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        brand: scale("brand", [300, 400, 500, 600]),
        ink: scale("ink", [950, 900, 850, 800, 750, 700, 600, 500, 400, 300, 200, 100]),
        rose: { 400: v("rose") },
        emerald: { 400: v("emerald") },
        amber: { 400: v("amber") },
        violet: { 400: v("violet") },
        sky: { 400: v("sky") },
      },
      fontFamily: {
        sans: ["-apple-system", "BlinkMacSystemFont", "Segoe UI", "Inter", "system-ui", "sans-serif"],
        mono: ["ui-monospace", "SFMono-Regular", "Menlo", "Consolas", "monospace"],
      },
      boxShadow: {
        panel: "0 1px 3px rgb(0 0 0 / 0.18), 0 12px 32px rgb(0 0 0 / 0.22)",
      },
      keyframes: {
        "fade-in": {
          "0%": { opacity: "0", transform: "translateY(4px)" },
          "100%": { opacity: "1", transform: "translateY(0)" },
        },
        shimmer: { "100%": { transform: "translateX(100%)" } },
      },
      animation: {
        "fade-in": "fade-in 0.16s ease-out",
        shimmer: "shimmer 1.4s infinite",
      },
    },
  },
  plugins: [],
};
