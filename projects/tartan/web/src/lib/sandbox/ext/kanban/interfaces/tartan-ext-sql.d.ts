/** @module Interface tartan:ext/sql@0.2.0 **/
/**
 * @throws {Error} To return the error of the result, throw it, or an `Error` that has it as its `payload`.
 */
export function exec(query: string, params: Array<Value>): Rows;
export type Value = ValueNull | ValueInteger | ValueReal | ValueText | ValueBlob;
export interface ValueNull {
  tag: 'null',
}
export interface ValueInteger {
  tag: 'integer',
  val: bigint,
}
export interface ValueReal {
  tag: 'real',
  val: number,
}
export interface ValueText {
  tag: 'text',
  val: string,
}
export interface ValueBlob {
  tag: 'blob',
  val: Uint8Array,
}
export interface Rows {
  columns: Array<string>,
  values: Array<Array<Value>>,
  rowsWritten: bigint,
}
export type Error = import('./tartan-ext-types.js').Error;
