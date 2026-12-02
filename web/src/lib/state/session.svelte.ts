import { api, ApiError, setUnauthorizedHandler } from '../api/client';
import type { Settings } from '../api/types';
import { live } from './live.svelte';

type Phase = 'checking' | 'signed_out' | 'signed_in' | 'unreachable';

class Session {
  phase = $state<Phase>('checking');
  notice = $state<'expired' | 'signed_out' | null>(null);
  settings = $state.raw<Settings | null>(null);
  settingsError = $state.raw<ApiError | null>(null);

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
      } else if (error.code === 'offline' || error.status >= 502) {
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
    this.settingsError = null;
    try {
      this.settings = await api.settings();
    } catch (error) {
      if (error instanceof ApiError) this.settingsError = error;
      else throw error;
    }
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
    this.notice = notice;
    this.settings = null;
    this.phase = 'signed_out';
  }
}

export const session = new Session();
