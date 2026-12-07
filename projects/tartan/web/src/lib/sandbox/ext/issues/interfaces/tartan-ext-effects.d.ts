/** @module Interface tartan:ext/effects@0.2.0 **/
/**
 * @throws {Error} To return the error of the result, throw it, or an `Error` that has it as its `payload`.
 */
export function emit(kind: string, subject: EntityRef | undefined, data: Json): void;
export type EntityRef = import('./tartan-ext-types.js').EntityRef;
export type Json = import('./tartan-ext-types.js').Json;
export type Error = import('./tartan-ext-types.js').Error;
