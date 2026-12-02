import { toasts } from './state/toasts.svelte';
import { S } from './strings';

/** The clipboard API needs HTTPS or localhost. A LAN address over HTTP uses the old way. */
export async function copyText(text: string): Promise<boolean> {
  let done = false;
  try {
    await navigator.clipboard.writeText(text);
    done = true;
  } catch {
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.className = 'fixed top-0 left-0 opacity-0';
    const host = document.querySelector('dialog[open]') ?? document.body;
    const focused = document.activeElement as HTMLElement | null;
    host.append(area);
    area.select();
    done = document.execCommand('copy');
    area.remove();
    focused?.focus();
  }
  if (done) toasts.announce(S.common.copied);
  else toasts.show({ kind: 'error', title: S.common.copyFailed });
  return done;
}
