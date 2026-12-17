import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource-variable/inter'
import './index.css'
import App from './App.tsx'

// Before anything renders: the app's first requests already go to the demo
if (__DEMO__) (await import('./demo')).installDemo()

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)

// Register service worker
if ('serviceWorker' in navigator) {
  window.addEventListener('load', () => {
    // updateViaCache: never take sw.js from the HTTP cache, even when a proxy gave it a long lifetime
    navigator.serviceWorker.register('/sw.js', { updateViaCache: 'none' }).catch(() => {
      // SW registration failed — app works fine without it
    });
  });
}
