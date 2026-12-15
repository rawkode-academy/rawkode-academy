/**
 * Pairing session states the backend never moves on from. `Cancelled` is
 * where a lock leaves a pairing that was still in progress.
 */
const FINISHED_PAIRING_STATES: ReadonlySet<string> = new Set(['Done', 'Failed', 'Cancelled']);

/** Whether the pairing has ended, so its status need not be polled again. */
export function isPairingFinished(state: string): boolean {
  return FINISHED_PAIRING_STATES.has(state);
}

/** Whether the pairing ended without pairing: it failed or a lock cancelled it. */
export function isPairingUnsuccessful(state: string): boolean {
  return isPairingFinished(state) && state !== 'Done';
}
