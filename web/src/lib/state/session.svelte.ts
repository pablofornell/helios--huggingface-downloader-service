import { api, ApiError, setUnauthorizedHandler, type SettingsChange } from '../api/client';
import type { Settings } from '../api/types';
import { live } from './live.svelte';

type Phase = 'checking' | 'signed_out' | 'signed_in' | 'unreachable';

class Session {
  phase = $state<Phase>('checking');
  notice = $state<'expired' | 'signed_out' | null>(null);
  settings = $state.raw<Settings | null>(null);
  settingsError = $state.raw<ApiError | null>(null);

  /** Grows with each change here. An answer to an older question is out of date. */
  #change = 0;

  constructor() {
    setUnauthorizedHandler(() => this.#expire());
  }

  /** The first request tells us if the cookie is still valid. */
  async start(): Promise<void> {
    try {
      this.settings = await api.settings();
      this.#enter();
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      if (error.status === 401) {
        this.phase = 'signed_out';
      } else if (error.status === 0 || error.status >= 502) {
        this.phase = 'unreachable';
      } else {
        // The session works, only the settings do not.
        this.settingsError = error;
        this.#enter();
      }
    }
  }

  async login(password: string): Promise<void> {
    await api.login(password);
    await this.loadSettings();
    this.#enter();
  }

  async loadSettings(): Promise<void> {
    const change = this.#change;
    this.settingsError = null;
    try {
      const settings = await api.settings();
      if (change === this.#change) this.settings = settings;
    } catch (error) {
      if (error instanceof ApiError) this.settingsError = error;
      else throw error;
    }
  }

  /** The number of files shows at once. A new folder shows when the server has accepted it. */
  async saveSettings(wanted: SettingsChange): Promise<void> {
    const before = this.settings?.parallel_files;
    this.#change += 1;
    this.#showParallel(wanted.parallel_files);
    try {
      const settings = await api.saveSettings(wanted);
      if (this.phase === 'signed_in') this.settings = settings;
    } catch (error) {
      if (wanted.parallel_files) this.#showParallel(before);
      throw error;
    } finally {
      this.#change += 1;
    }
  }

  async saveToken(token: string): Promise<void> {
    await this.#replaceSettings(() => api.saveToken(token));
  }

  async removeToken(): Promise<void> {
    await this.#replaceSettings(() => api.removeToken());
  }

  async #replaceSettings(ask: () => Promise<Settings>): Promise<void> {
    this.#change += 1;
    try {
      const settings = await ask();
      if (this.phase === 'signed_in') this.settings = settings;
    } finally {
      this.#change += 1;
    }
  }

  #showParallel(parallel_files: number | undefined): void {
    if (this.settings && parallel_files) this.settings = { ...this.settings, parallel_files };
  }

  async logout(): Promise<void> {
    await api.logout();
    this.#leave('signed_out');
  }

  #enter(): void {
    this.notice = null;
    this.phase = 'signed_in';
    live.start();
  }

  #expire(): void {
    if (this.phase !== 'signed_in') return;
    this.#leave('expired');
  }

  #leave(notice: 'expired' | 'signed_out'): void {
    live.stop();
    this.#change += 1;
    this.notice = notice;
    this.settings = null;
    this.phase = 'signed_out';
  }
}

export const session = new Session();
