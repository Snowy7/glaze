/** @module Interface glaze:plugin/pipes@0.1.0 **/
export function open(name: string): bigint;
export function write(pipe: bigint, bytes: Uint8Array): void;
export function close(pipe: bigint): void;
/**
 * One HTTP/1.1 request over the pipe `name` (the Docker engine, Tailscale's LocalAPI). The
 * URL's path and query are sent and its host goes in `Host`; the reply arrives as
 * `event::http` with the returned id.
 */
export function httpRequest(name: string, request: Request): bigint;
export type Error = import('./glaze-plugin-types.js').Error;
export type Request = import('./glaze-plugin-http.js').Request;
export type PipeEvent = PipeEventData | PipeEventClosed;
export interface PipeEventData {
  tag: 'data',
  val: [bigint, Uint8Array],
}
export interface PipeEventClosed {
  tag: 'closed',
  val: bigint,
}
