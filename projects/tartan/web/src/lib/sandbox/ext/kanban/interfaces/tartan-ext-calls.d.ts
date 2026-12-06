/** @module Interface tartan:ext/calls@0.2.0 **/
/**
 * @throws {Error} To return the error of the result, throw it, or an `Error` that has it as its `payload`.
 */
export function call(extension: string, repo: string | undefined, tool: string, args: Json): Json;
export type Json = import('./tartan-ext-types.js').Json;
export type Error = import('./tartan-ext-types.js').Error;
