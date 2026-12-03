# `@iyowei/cli-tty`

Zero-dependency terminal display width, color capability detection, ANSI SGR styling, and Braille spinner / shimmer rendering primitives for dual-runtime (Bun / Node.js `>= 22.18.0`) CLI applications.

## Modules & Exports

- **Display width & wrapping (`src/width.ts`, 100% pure)**:
  - `stripAnsi`, `isZeroWidthCodePoint`, `isFullWidthCodePoint`, `charWidth`, `displayWidth`
  - `padEndDisplay`, `padStartDisplay`, `truncateDisplay`, `wrapDisplay`, `wrapMultiline`, `countPhysicalLines`
- **Color capability & SGR styling (`src/color-core.ts` pure core + `src/color-detect.ts` host adapter)**:
  - `isColorAllowedByEnv`, `resolveColorChannels`, `isTrueColorEnv`, `isLightBackgroundEnv`
  - `paintSgr`, `paintFg`, `paintFgOnBg`
  - `detectColorChannels`, `supportsStreamColor`, `supportsTrueColor`, `detectLightTerminal`
- **TTY Braille spinner & shimmer (`src/spinner-core.ts` pure core + `src/spinner-controller.ts` injectable controller)**:
  - `BRAILLE_SPINNER_FRAMES`, `DEFAULT_SPINNER_INTERVAL_MS`, `CLEAR_LINE_SEQ`, `DEFAULT_SHIMMER_PALETTE`
  - `spinnerFrameAt`, `formatElapsedMs`, `renderShimmerText`, `formatSpinnerLine`, `createTtySpinner`
- **Interactive readline & confirmation (`src/readline-session.ts`)**:
  - `createReadlineSession`, `parseConfirmAnswer`, `promptConfirmOnce`
  - Types: `ConfirmPromptResult`, `ReadlineSession`, `ReadlineSessionOptions`

## Design Notes

- `"sideEffects": false` ensures bundlers tree-shake unused subsystems (for example, consumers importing only color helpers do not bundle spinner code).
- Pure calculation cores (`width.ts`, `color-core.ts`, `spinner-core.ts`) perform zero host I/O, keeping deterministic unit testing and future cross-language porting straightforward.
