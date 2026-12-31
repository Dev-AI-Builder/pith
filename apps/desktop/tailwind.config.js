/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  darkMode: "class",
  theme: {
    extend: {
      colors: {
        obsidian: "#0b1020",
        surface: "#12182b",
        line: "#222b45",
        accent: "#6366f1",
      },
    },
  },
  plugins: [],
};
