import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  build: {
    chunkSizeWarningLimit: 3000,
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
