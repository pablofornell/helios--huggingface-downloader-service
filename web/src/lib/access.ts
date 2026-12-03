import { isCountry } from './countries';
import type { AccessAnswers, AccessField } from './api/types';

/** One question of a form, with the answer that is in it now. */
export interface Answer {
  field: AccessField;
  value: string | boolean;
  /** What the server filled in, or null. */
  filled: string | boolean | null;
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** An answer that the control cannot show must not be sent unseen. */
function usable(field: AccessField): string | boolean {
  if (field.type === 'checkbox') return field.value === true;
  const value = typeof field.value === 'string' ? field.value : '';
  if (field.type === 'date_picker') return DATE.test(value) ? value : '';
  if (field.type === 'country') return isCountry(value) ? value : '';
  if (field.type === 'select') return field.options.some((option) => option.value === value) ? value : '';
  return value;
}

/**
 * `before` keeps what the user wrote when the form is loaded again. Without `sameForm` no box is ticked, not even
 * by the profile: each was a yes to the old text.
 */
export function toAnswers(fields: AccessField[], before: Answer[] = [], sameForm = true): Answer[] {
  return fields.map((field) => {
    const value = usable(field);
    const filled = value === true || (typeof value === 'string' && value.trim() !== '') ? value : null;
    const old = before.find((answer) => answer.field.name === field.name && answer.field.type === field.type);
    // A box that the user changed stays as it is.
    if (field.type === 'checkbox') return { field, filled, value: sameForm && (old ? old.value === true : value) };
    const kept = old && old.value !== old.filled && old.value !== '' ? usable({ ...field, value: old.value }) : null;
    return { field, filled, value: kept || value };
  });
}

export const isMissing = ({ value }: Answer): boolean => (typeof value === 'string' ? value.trim() === '' : !value);

/** These answers come from a list. The server compares them with it, so they are sent as they are. */
const LISTED = new Set(['select', 'country', 'date_picker']);

export const toRequest = (answers: Answer[]): AccessAnswers =>
  Object.fromEntries(
    answers.map(({ field, value }) => [field.name, typeof value === 'string' && !LISTED.has(field.type) ? value.trim() : value]),
  );

/** Labels are the same when only case and punctuation differ. */
export function labelKey(label: string): string {
  const letters = label.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '');
  return letters || label.trim().toLowerCase();
}
