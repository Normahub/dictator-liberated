import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

const here = dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: [
      {
        find: '@dictator-liberated/design-tokens/tokens.css',
        replacement: resolve(here, '../../packages/design-tokens/src/tokens.css'),
      },
      {
        find: '@dictator-liberated/design-tokens/motion',
        replacement: resolve(here, '../../packages/design-tokens/src/motion.ts'),
      },
      {
        find: '@dictator-liberated/design-tokens',
        replacement: resolve(here, '../../packages/design-tokens/src/index.ts'),
      },
      {
        find: '@dictator-liberated/i18n/plurals',
        replacement: resolve(here, '../../packages/i18n/src/plurals.ts'),
      },
      {
        find: '@dictator-liberated/i18n/rtl',
        replacement: resolve(here, '../../packages/i18n/src/rtl.ts'),
      },
      {
        find: '@dictator-liberated/i18n',
        replacement: resolve(here, '../../packages/i18n/src/index.ts'),
      },
    ],
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/__tests__/setup.ts'],
    include: ['src/__tests__/**/*.test.{ts,tsx}'],
  },
});
