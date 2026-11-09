import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { viteSingleFile } from 'vite-plugin-singlefile';

// `vite build` makes the app the local server hosts (web/app/dist). `--mode single` makes
// one self-contained HTML file (everything inlined) for sharing a playable build without
// the server: play and replays work, league and training need the server.
export default defineConfig(({ mode }) => ({
  plugins: mode === 'single' ? [react(), viteSingleFile()] : [react()],
  base: './',
  resolve: {
    // the single file takes fonts from Google Fonts rather than inlining every subset
    alias: mode === 'single' ? [{ find: /^\.\/fonts$/, replacement: fileURLToPath(new URL('./src/fonts-cdn.ts', import.meta.url)) }] : [],
  },
  build: {
    outDir: mode === 'single' ? 'dist-single' : 'dist',
    assetsInlineLimit: mode === 'single' ? 100_000_000 : 4096,
    chunkSizeWarningLimit: 2000,
  },
  server: {
    port: 5173,
    // changeOrigin: the server accepts only its own Host (crates/arena-server, guard.rs)
    proxy: { '/api': { target: 'http://127.0.0.1:8770', ws: true, changeOrigin: true } },
  },
  test: { environment: 'node' },
}));
