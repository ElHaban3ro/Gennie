import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { join } from 'node:path';

// Reutiliza solo la instalación de Gennie Web. Cada página abre un contexto efímero.
export async function openBrowser() {
  const runtime = join(homedir(), 'Library/Application Support/Gennie/browser/runtime-patchright-1.64.2');
  const { chromium } = createRequire(import.meta.url)(join(runtime, 'node_modules/patchright'));
  return chromium.launch({
    headless: true,
    chromiumSandbox: true,
    executablePath: join(runtime, 'Gennie Web.app/Contents/MacOS/Google Chrome for Testing'),
  });
}
