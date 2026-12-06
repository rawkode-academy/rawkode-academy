/** @module Interface tartan:ext/types@0.2.0 **/
export interface EntityRef {
  kind: string,
  id: string,
}
/**
 * # Variants
 * 
 * ## `"user"`
 * 
 * ## `"agent"`
 * 
 * ## `"ext"`
 * 
 * ## `"system"`
 */
export type ActorKind = "user" | "agent" | "ext" | "system";
export interface Actor {
  kind: ActorKind,
  id: string,
  onBehalfOf?: string,
}
/**
 * # Variants
 * 
 * ## `"enforce"`
 * 
 * ## `"shadow"`
 */
export type InstallMode = "enforce" | "shadow";
export type Json = string;
export interface SlotContext {
  slot?: string,
  contribution?: string,
  node: string,
  repo?: string,
  gitRef?: string,
  path?: string,
  entity?: EntityRef,
  viewer?: Actor,
  rights: Array<string>,
  route: Array<[string, string]>,
  mode: InstallMode,
  extra?: Json,
}
export interface Event {
  id: string,
  seq: bigint,
  kind: string,
  source: string,
  node: string,
  repo?: string,
  subject?: EntityRef,
  actor: Actor,
  causedBy?: string,
  correlation?: string,
  timeMs: bigint,
  depth: number,
  shadow: boolean,
  data: Json,
}
export type Error = ErrorDenied | ErrorNotFound | ErrorInvalid | ErrorConflict | ErrorUnavailable | ErrorInternal;
export interface ErrorDenied {
  tag: 'denied',
  val: string,
}
export interface ErrorNotFound {
  tag: 'not-found',
  val: string,
}
export interface ErrorInvalid {
  tag: 'invalid',
  val: string,
}
export interface ErrorConflict {
  tag: 'conflict',
  val: string,
}
export interface ErrorUnavailable {
  tag: 'unavailable',
  val: string,
}
export interface ErrorInternal {
  tag: 'internal',
  val: string,
}
/**
 * # Variants
 * 
 * ## `"allow"`
 * 
 * ## `"advise"`
 * 
 * ## `"veto"`
 */
export type Verdict = "allow" | "advise" | "veto";
export interface GateDecision {
  verdict: Verdict,
  message: string,
  annotations: Json,
  fullScan: boolean,
}
