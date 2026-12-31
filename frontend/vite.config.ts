import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// GitHub Pages serves a project site (not a custom domain) under
// /<repo-name>/, so asset URLs need that prefix only for that build.
export default defineConfig({
  base: process.env.GITHUB_PAGES ? "/plandelta/" : "/",
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    proxy: {
      "/health": "http://127.0.0.1:3000",
      "/api": "http://127.0.0.1:3000",
    },
  },
});
