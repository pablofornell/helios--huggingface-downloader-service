export type ThemeChoice = 'system' | 'light' | 'dark';

const KEY = 'hgds.theme';
const media = window.matchMedia('(prefers-color-scheme: dark)');

function read(): ThemeChoice {
  try {
    const value = localStorage.getItem(KEY);
    return value === 'light' || value === 'dark' ? value : 'system';
  } catch {
    return 'system';
  }
}

class Theme {
  choice = $state<ThemeChoice>(read());
  #systemDark = $state(media.matches);

  constructor() {
    media.addEventListener('change', (event) => {
      this.#systemDark = event.matches;
      this.#apply();
    });
    window.addEventListener('storage', (event) => {
      if (event.key !== KEY) return;
      this.choice = read();
      this.#apply();
    });
    this.#apply();
  }

  get dark(): boolean {
    return this.choice === 'system' ? this.#systemDark : this.choice === 'dark';
  }

  set(choice: ThemeChoice): void {
    this.choice = choice;
    try {
      if (choice === 'system') localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, choice);
    } catch {
      // The choice still works until the page closes.
    }
    this.#apply();
  }

  toggle(): void {
    this.set(this.dark ? 'light' : 'dark');
  }

  #apply(): void {
    document.documentElement.dataset.theme = this.dark ? 'dark' : 'light';
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute('content', this.dark ? '#0b0f17' : '#ffffff');
  }
}

export const theme = new Theme();
