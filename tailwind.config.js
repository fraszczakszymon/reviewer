/** Colours come from CSS tokens in src/index.css, which switch with the macOS appearance. */
const token = (name) => `rgb(var(--${name}) / <alpha-value>)`;

/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        window: token("window"),
        sidebar: token("sidebar"),
        surface: token("surface"),
        raised: token("raised"),
        separator: token("separator"),
        fg: token("fg"),
        muted: token("muted"),
        subtle: token("subtle"),
        accent: token("accent"),
        "on-accent": token("on-accent"),
        danger: token("danger"),
        success: token("success"),
        warning: token("warning"),
        done: token("done"),
      },
      fontFamily: {
        sans: [
          "-apple-system",
          "BlinkMacSystemFont",
          "SF Pro Text",
          "Helvetica Neue",
          "sans-serif",
        ],
        mono: ["ui-monospace", "SF Mono", "SFMono-Regular", "Menlo", "monospace"],
      },
      // macOS type scale: 13px body, 11px small print.
      fontSize: {
        "2xs": ["10px", "13px"],
        xs: ["11px", "14px"],
        sm: ["12px", "16px"],
        base: ["13px", "18px"],
        lg: ["15px", "20px"],
        xl: ["20px", "26px"],
      },
    },
  },
  plugins: [],
};
