import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { execSync } from 'child_process'
import { resolve } from 'path'

const gitHash = process.env.GIT_HASH
  || (() => { try { return execSync('git rev-parse --short HEAD').toString().trim(); } catch { return 'dev'; } })();

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  define: {
    __GIT_HASH__: JSON.stringify(gitHash),
  },
  build: {
    chunkSizeWarningLimit: 3000,
    rollupOptions: {
      input: {
        main: resolve(__dirname, 'index.html'),
        silentRenew: resolve(__dirname, 'silent-renew.html'),
      },
    },
  },
  server: {
    proxy: {
      '/api': {
        target: process.env.API_TARGET || 'http://localhost:5130',
        changeOrigin: true,
      },
      '/hubs': {
        target: process.env.API_TARGET || 'http://localhost:5130',
        changeOrigin: true,
        ws: true,
      },
    },
  },
})
