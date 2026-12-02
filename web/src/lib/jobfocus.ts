/**
 * A click on Pause, Resume or Retry moves the job to another section, and its buttons are made new.
 * The browser then drops the focus. This remembers the button, so that its successor gets the focus.
 */
let kept: { id: string; action: string; keyboard: boolean } | null = null;

export const jobFocus = {
  enter(id: string, event: FocusEvent): void {
    const button = event.target as HTMLElement;
    kept = { id, action: button.dataset.action ?? '', keyboard: button.matches(':focus-visible') };
  },

  /** The user went somewhere else. A button that was removed does not count. */
  leave(event: FocusEvent): void {
    const button = event.target as HTMLElement;
    const left = kept;
    setTimeout(() => {
      if (kept === left && button.isConnected && document.activeElement !== button) kept = null;
    });
  },

  restore(id: string, box: HTMLElement | undefined): void {
    if (!box?.isConnected || kept?.id !== id) return;
    if (document.activeElement && document.activeElement !== document.body) return;
    const { action, keyboard } = kept;
    const same = box.querySelector<HTMLElement>(`[data-action="${action}"]`);
    // Cancel and Remove have a question box and their own place for the focus.
    const target = same ?? (/^(?:pause|resume|retry)$/.test(action) ? box.querySelector<HTMLElement>('button') : null);
    // A mouse user looks at the old place, so the page must not jump.
    target?.focus({ preventScroll: !keyboard });
  },

  /** Its buttons left the page. If no new ones came, the job is done and not in this list any more. */
  gone(id: string): void {
    setTimeout(() => {
      if (kept?.id !== id || document.getElementById(`job-${id}`)) return;
      kept = null;
      if (document.activeElement && document.activeElement !== document.body) return;
      document.querySelector<HTMLElement>('main h1')?.focus({ preventScroll: true });
    }, 50);
  },
};
