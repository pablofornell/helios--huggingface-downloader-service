/** The time, new every minute. Call it while a component starts. A hidden tab stands still, and catches up when it is shown. */
export function minuteClock(): { readonly now: number } {
  let now = $state(Date.now());
  $effect(() => {
    const tick = () => {
      if (!document.hidden) now = Date.now();
    };
    const timer = setInterval(tick, 60_000);
    document.addEventListener('visibilitychange', tick);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', tick);
    };
  });
  return {
    get now() {
      return now;
    },
  };
}
