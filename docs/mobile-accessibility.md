# Mobile accessibility

Rules for screens in `mobile/`, and the audit of the anchors list, corridors list and dashboard (#3082).

## Rules

- **Labels:** a card is read as one item, so its `accessibilityLabel` must include every figure shown on it. Say "to" instead of "→".
- **Controls:** never put a button inside a view that has `accessible`. VoiceOver reads only the outer view, so the button cannot be reached.
- **Roles:** use `button`, `header`, `alert` and `progressbar` where they apply. Buttons are at least 44 points high.
- **Text size:** do not set `allowFontScaling={false}`, `maxFontSizeMultiplier` or `numberOfLines` on content. Use `useLargeText()` to stack rows when the system font scale is 1.5 or more.
- **Contrast:** text needs a ratio of at least 4.5:1 (WCAG 2.1 AA).

`mobile/src/__tests__/accessibilityAudit.test.tsx` checks these rules on the three screens, in every state: data, empty, loading, error, sample data and cached data. Add new screens to its `SCREENS` list.

## What the audit found

| Problem | Fix |
|---------|-----|
| The Retry button was inside an `accessible` error banner | Only the error text is the alert now |
| Card labels left out assets, transactions, failure rate, liquidity, payments and latency | Added to the labels |
| The "preview only" note on sample data was not read out | Added to the banner label |
| Errors and warnings were not announced on Android | Added `accessibilityLiveRegion` |
| Rows stayed side by side at large text sizes | Rows are stacked from font scale 1.5 |
| Low contrast text, see below | Darker colours |

| Text | Before | After |
|------|--------|-------|
| Empty list message | `#999`, 2.55 | `#4B5563`, 6.77 |
| Subtitles on the page background | `#6B7280`, 4.33 | `#4B5563`, 6.77 |
| Dashboard rate and Retry button (iOS) | `#007AFF`, 4.02 | `#0062CC`, 5.80 |

Ratios are for the iOS page background `#F2F2F7`, or white for the last row.

The anchor's shortened account address and the corridor ID are left out of the labels on purpose. They are long to listen to, and both are on the detail screen.

## Screen reader check

Automated tests cannot hear what a screen reader says. Do this on a device with VoiceOver (iOS) or TalkBack (Android) before a release:

1. Open the dashboard. Swipe through it. The title and "Top corridors" are headers, and each card is read once with all its figures.
2. Open the corridors and anchors lists. Each card is read as a button. Double tap opens its detail screen.
3. Turn on airplane mode and refresh. The warning is read out.
4. When a screen shows an error, swipe to Retry and double tap it.
5. Set the system text to its largest size. Rows are stacked and no text is cut off.
