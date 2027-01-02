/** @module Interface glaze:plugin/websocket@0.1.0 **/
export function connect(url: string): bigint;
export function send(socket: bigint, message: Message): void;
export function close(socket: bigint): void;
export function connectWith(request: ConnectRequest): bigint;
export type Error = import('./glaze-plugin-types.js').Error;
export type Header = import('./glaze-plugin-http.js').Header;
export type Message = MessageText | MessageBinary;
export interface MessageText {
  tag: 'text',
  val: string,
}
export interface MessageBinary {
  tag: 'binary',
  val: Uint8Array,
}
export type SocketEvent = SocketEventOpened | SocketEventMessage | SocketEventClosed;
export interface SocketEventOpened {
  tag: 'opened',
  val: bigint,
}
export interface SocketEventMessage {
  tag: 'message',
  val: [bigint, Message],
}
export interface SocketEventClosed {
  tag: 'closed',
  val: [bigint, string | undefined],
}
/**
 * `connect` with request headers (`Authorization`, a ticket) and subprotocols
 * (`Sec-WebSocket-Protocol`, e.g. obs-websocket's `obswebsocket.json`).
 */
export interface ConnectRequest {
  url: string,
  headers: Array<Header>,
  protocols: Array<string>,
}
