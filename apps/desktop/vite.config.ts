import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes('node_modules')) {
            if (
              id.includes('/react/') ||
              id.includes('/react-dom/') ||
              id.includes('/scheduler/')
            ) {
              return 'react-vendor';
            }
            if (id.includes('@tauri-apps')) {
              return 'tauri-vendor';
            }
            return 'vendor';
          }
          if (id.includes('/packages/i18n/')) {
            return 'i18n';
          }
          if (id.includes('/apps/desktop/src/bridge/')) {
            return 'bridge';
          }
          if (id.includes('/screens/s16_chat/')) {
            return 'chat';
          }
          if (id.includes('/screens/s07_computer/') || id.includes('/components/vnc/')) {
            return 'computer';
          }
          if (id.includes('/screens/s08_plugins/')) {
            return 'plugins';
          }
          if (id.includes('/components/hud/') || id.includes('/screens/s05_hud_screen/')) {
            return 'hud';
          }
          if (id.includes('/screens/s01_tray/')) {
            return 'tray';
          }
          if (id.includes('/screens/s06_models/')) {
            return 'models';
          }
          if (id.includes('/screens/s03_dictation/')) {
            return 'dictation';
          }
          return undefined;
        },
      },
    },
  },
});
