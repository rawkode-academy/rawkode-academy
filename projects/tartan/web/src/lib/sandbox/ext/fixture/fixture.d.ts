// world root:component/root
export type SlotContext = import('./interfaces/tartan-ext-types.js').SlotContext;
export type Event = import('./interfaces/tartan-ext-types.js').Event;
export type Error = import('./interfaces/tartan-ext-types.js').Error;
export type Json = import('./interfaces/tartan-ext-types.js').Json;
export type GateDecision = import('./interfaces/tartan-ext-types.js').GateDecision;
import type * as TartanExtCalls from './interfaces/tartan-ext-calls.js'; // tartan:ext/calls@0.2.0
import type * as TartanExtEffects from './interfaces/tartan-ext-effects.js'; // tartan:ext/effects@0.2.0
import type * as TartanExtSql from './interfaces/tartan-ext-sql.js'; // tartan:ext/sql@0.2.0
import type * as TartanExtTypes from './interfaces/tartan-ext-types.js'; // tartan:ext/types@0.2.0
export interface ImportObject {
  "tartan:ext/calls@0.2.0": typeof TartanExtCalls,
  "tartan:ext/effects@0.2.0": typeof TartanExtEffects,
  "tartan:ext/sql@0.2.0": typeof TartanExtSql,
  "tartan:ext/types@0.2.0": typeof TartanExtTypes,
}
export interface Root {
  /**
  * @throws {Error} The error of the result.
  */
  init(): void,
  /**
  * @throws {Error} The error of the result.
  */
  onEvent(e: Event): void,
  /**
  * @throws {Error} The error of the result.
  */
  onTimer(key: string): void,
  /**
  * @throws {Error} The error of the result.
  */
  gate(point: string, input: Json, ctx: SlotContext): GateDecision,
  /**
  * @throws {Error} The error of the result.
  */
  echo(e: Event, input: Json): Array<string>,
  /**
  * @throws {Error} The error of the result.
  */
  render(renderer: string, ctx: SlotContext, props: Json): Json,
  /**
  * @throws {Error} The error of the result.
  */
  badges(ctx: SlotContext): Json,
  /**
  * @throws {Error} The error of the result.
  */
  onAction(action: string, payload: Json, ctx: SlotContext): Json,
  /**
  * @throws {Error} The error of the result.
  */
  callTool(name: string, args: Json, ctx: SlotContext): Json,
  /**
  * @throws {Error} The error of the result.
  */
  provideContext(req: Json): Json,
  /** Permanently stop this instance and dispose guest-owned host resources. */
  readonly _util: { stop(): void; whenIdle(): Promise<void>; };
}
export type Result<T, E> = { tag: 'ok', val: T } | { tag: 'err', val: E };

/**
* Options accepted by `instantiate`.
*/
export interface InstantiateOptions {
  /**
  * Whether this instance logs debugging information with `console.debug`.
  * Bindings contain the statements that log only when they were generated
  * with the `debug` runtime profile.
  * Defaults to whether the JCO_DEBUG environment variable is set when
  * instantiation begins. Later changes to the options or to the
  * environment do not affect the instance.
  */
  debug?: boolean;
  /**
  * Called with each trap of this instance as it happens, in whichever
  * task: including one a guest left running, which no call of the host's
  * would otherwise fail for. Not called for stopping the instance, which
  * it may do itself.
  */
  onTrap?: (error: WebAssembly.RuntimeError) => void;
  /** Runtime overrides for this instance. */
  shim?: {
    /** Platform globals used instead of those on `globalThis`. */
    globals?: {
      /**
      * The WebAssembly implementation used by this instance,
      * including by the default `instantiateCore`. Defaults to
      * `globalThis.WebAssembly`.
      */
      WebAssembly?: typeof WebAssembly;
    };
  };
}


/**
* Instantiates this component with the provided imports and
* returns a map of all the exports of the component.
*
* This function is intended to be similar to the
* `WebAssembly.Instantiate` constructor. The second `imports`
* argument is the "import object" for wasm, except here it
* uses component-model-layer types instead of core wasm
* integers/numbers/etc.
*
* The first argument to this function, `getCoreModule`, is
* used to compile core wasm modules within the component.
* Components are composed of core wasm modules and this callback
* will be invoked per core wasm module. The caller of this
* function is responsible for reading the core wasm module
* identified by `path` and returning its compiled
* `WebAssembly.Module` object. This would use the
* `WebAssembly.Module` constructor on the web, for example.
*
* The optional `options` argument configures instantiation; see
* `InstantiateOptions`.
*/
export function instantiate(
getCoreModule: (path: string) => WebAssembly.Module,
imports: ImportObject,
instantiateCore?: (module: WebAssembly.Module, imports: Record<string, any>) => WebAssembly.Instance,
options?: InstantiateOptions
): Root;
export function instantiate(
getCoreModule: (path: string) => WebAssembly.Module | Promise<WebAssembly.Module>,
imports: ImportObject,
instantiateCore?: (module: WebAssembly.Module, imports: Record<string, any>) => WebAssembly.Instance | Promise<WebAssembly.Instance>,
options?: InstantiateOptions
): Root | Promise<Root>;

