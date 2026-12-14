import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

function serveMockHtmlAtRoot(): Plugin {
  return {
    name: 'dictator-liberated-mock-root-rewrite',
    configureServer(server) {
      server.middlewares.use((req, _res, next) => {
        if (req.url) {
          const qIdx = req.url.indexOf('?');
          const pathname = qIdx >= 0 ? req.url.slice(0, qIdx) : req.url;
          const search = qIdx >= 0 ? req.url.slice(qIdx) : '';
          if (pathname === '/' || pathname === '/index.html') {
            req.url = `/mock.html${search}`;
          }
        }
        next();
      });
    },
  };
}

export default defineConfig({
  plugins: [serveMockHtmlAtRoot(), react()],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1421,
    strictPort: true,
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    outDir: 'dist-mock',
    emptyOutDir: true,
    target: 'es2022',
    rollupOptions: {
      input: 'mock.html',
    },
  },
});
