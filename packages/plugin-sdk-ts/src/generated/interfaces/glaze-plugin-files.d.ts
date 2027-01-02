/** @module Interface glaze:plugin/files@0.1.0 **/
/**
 * `path` exactly as declared, e.g. `~/.t3/userdata/server-runtime.json`.
 */
export function read(path: string): Uint8Array | undefined;
export type Error = import('./glaze-plugin-types.js').Error;
