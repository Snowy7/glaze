/** @module Interface glaze:plugin/process@0.1.0 **/
export function run(request: RunRequest): bigint;
export type Error = import('./glaze-plugin-types.js').Error;
export interface RunRequest {
  /**
   * A bare name found on `PATH` (with `PATHEXT`), or an absolute path whose file name
   * without its extension (`.exe`, `.cmd`, `.bat`, `.com`) is the declared name.
   */
  exe: string,
  args: Array<string>,
  /**
   * Default 15000, at most 60000.
   */
  timeoutMs?: number,
}
