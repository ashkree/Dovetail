import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  // The content policy allows data: addresses for pictures only, so every font stays a file.
  build: { assetsInlineLimit: 0 },
  server: {
    port: 47815,
    strictPort: true,
    // `dovetail-gui --mock --serve`, for the page in a browser.
    proxy: { "/bridge": "http://127.0.0.1:47816" },
  },
});
