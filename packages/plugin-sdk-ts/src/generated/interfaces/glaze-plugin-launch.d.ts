/** @module Interface glaze:plugin/launch@0.1.0 **/
/**
 * A URL, file or app (`launch`).
 */
export function open(target: string): void;
export function inspect(app: string): DesktopStatus;
export type Error = import('./glaze-plugin-types.js').Error;
/**
 * Read an app's public desktop-status.json, verifying its pid belongs to that app.
 * App is one folder name under AppData; no private databases or account tokens are read.
 */
export interface DesktopStatus {
  installed: boolean,
  running: boolean,
  marker?: string,
}
