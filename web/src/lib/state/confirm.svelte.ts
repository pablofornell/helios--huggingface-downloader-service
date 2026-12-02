export interface ConfirmRequest {
  title: string;
  paragraphs: string[];
  /** Shown in a mono box, for example a path. */
  code?: string;
  warning?: string;
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
}

class Confirm {
  request = $state.raw<ConfirmRequest | null>(null);
  #resolve: ((answer: boolean) => void) | null = null;

  ask(request: ConfirmRequest): Promise<boolean> {
    this.#resolve?.(false);
    this.request = request;
    return new Promise((resolve) => {
      this.#resolve = resolve;
    });
  }

  answer(value: boolean): void {
    this.request = null;
    this.#resolve?.(value);
    this.#resolve = null;
  }
}

export const confirm = new Confirm();
