/**
 * Deterministic macOS WebKit `AXUIElement` binding helper.
 *
 * In macOS `WKWebView` (`WebAccessibilityObjectWrapperMac`):
 * - `id` maps 1:1 to `AXDOMIdentifier`
 * - `aria-label` maps 1:1 to `AXDescription` (whereas inner text alone only sets `AXTitle`
 *   and leaves `AXDescription` empty!)
 * - `data-automation-id` mirrors `id` for `nexus-ui-auto` white-box cross-checks.
 */
export interface AxIdentifiers {
  readonly id: `nx-${string}`;
  readonly "data-automation-id": `nx-${string}`;
  readonly "aria-label": string;
}

export function axProps(id: `nx-${string}`, ariaLabel: string): AxIdentifiers {
  return {
    id,
    "data-automation-id": id,
    "aria-label": ariaLabel,
  };
}
