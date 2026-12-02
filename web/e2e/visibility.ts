import type { BrowserContext, Page } from '@playwright/test';

// Playwright keeps every page "visible", also the ones behind others. So the tests replace what the
// page can read (`document.visibilityState`) and send the event that a browser sends. Everything
// behind that is real: timers, connections, and in the real tests the limit of six per server.

/** Pages of this context start visible, or hidden if their address has `background` in its query. */
export async function emulateVisibility(target: BrowserContext | Page): Promise<void> {
  await target.addInitScript(() => {
    const world = window as never as { __visibility: DocumentVisibilityState };
    world.__visibility = new URLSearchParams(location.search).has('background') ? 'hidden' : 'visible';
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => world.__visibility });
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => world.__visibility === 'hidden' });
  });
}

export async function setVisible(page: Page, visible: boolean): Promise<void> {
  await page.evaluate((state) => {
    (window as never as { __visibility: string }).__visibility = state;
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  }, visible ? 'visible' : 'hidden');
}
