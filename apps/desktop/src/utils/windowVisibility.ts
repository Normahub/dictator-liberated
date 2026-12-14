/**
 * Shared window visibility & focus state for throttling periodic timers
 * and pausing animations when the window is hidden or unfocused (BUG-04 / NORM-699).
 */

let tauriWindowVisible = true;
let tauriWindowFocused = true;
let browserWindowFocused = true;

export function isDocumentHidden(): boolean {
  return (
    typeof document !== 'undefined' &&
    (document.hidden || document.visibilityState === 'hidden')
  );
}

export function setTauriWindowVisibility(visible: boolean, focused: boolean): void {
  tauriWindowVisible = visible;
  tauriWindowFocused = focused;
}

export function setBrowserWindowFocused(focused: boolean): void {
  browserWindowFocused = focused;
}

export function resetWindowVisibilityState(): void {
  tauriWindowVisible = true;
  tauriWindowFocused = true;
  browserWindowFocused = true;
}

/**
 * True when the window is hidden (minimized, occluded/hidden to tray, or document hidden).
 */
export function isWindowHidden(): boolean {
  return isDocumentHidden() || !tauriWindowVisible;
}

/**
 * True when the window is hidden OR unfocused (backgrounded).
 * Non-critical periodic UI timers should skip work while true.
 */
export function isWindowBackgrounded(): boolean {
  return (
    isDocumentHidden() ||
    !tauriWindowVisible ||
    !tauriWindowFocused ||
    !browserWindowFocused
  );
}
