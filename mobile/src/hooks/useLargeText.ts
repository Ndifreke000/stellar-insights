import { useWindowDimensions } from 'react-native';

/** Font scale from which side-by-side content no longer fits on a phone. */
const LARGE_TEXT_SCALE = 1.5;

/**
 * True when the user's system font size is large enough that rows should be
 * stacked. Updates when the setting changes while the app is open.
 */
export function useLargeText(): boolean {
  return useWindowDimensions().fontScale >= LARGE_TEXT_SCALE;
}
