import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  define: {
    // Tells barrven.com which app feedback comes from. Not in the repository: see README.md.
    __FEEDBACK_KEY__: JSON.stringify(process.env.KEYSTROKE_COMPOSER_FEEDBACK_KEY?.trim() ?? ""),
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: ["es2022", "chrome105", "safari15"],
    minify: "esbuild",
    sourcemap: false,
  },
});
