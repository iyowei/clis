/**
 * redd-cli 终端 UI 构件统一导出入口。
 */
export {
  SUMMARY_LABEL_COL,
  type SemanticTheme,
  charWidth,
  countPhysicalLines,
  currentTheme,
  detectLightTerminal,
  displayWidth,
  eraseBlock,
  fg,
  getBoxWidth,
  getTermCols,
  hasColor,
  hasStderrColor,
  hideCursor,
  isInteractive,
  isTrueColor,
  padEndDisplay,
  paintSurface,
  palette,
  restoreDefaultCursor,
  showAppleBarCursor,
  stripAnsi,
  truncateDisplay,
  wrapDisplay,
  wrapMultiline,
} from './ansi.ts';
export {
  type LineQueueReader,
  closeSharedLineReader,
  createLineQueueReader,
  readNonInteractiveLine,
} from './line-reader.ts';
export {
  type AskConfirmConfig,
  PromptCancelledError,
  type SelectConfig,
  type SelectOption,
  askConfirm,
  isPromptCancelledError,
  selectOption,
  tokenizeKeyStream,
} from './prompts.ts';
export {
  type RawSessionControls,
  type RawSessionHandlers,
  withRawModeSession,
} from './raw-session.ts';
export { type AskTextConfig, askText } from './text-input.ts';
export {
  type EphemeralCardRenderOptions,
  type NextStepsRenderOptions,
  type ParsedNextStep,
  formatEphemeralCredentialsLines,
  formatNextStepsLines,
  parseNextStepDisplay,
  printEphemeralCredentialsCard,
  printNextSteps,
} from './outcome-widgets.ts';
export {
  drawBox,
  formatBoxLines,
  formatFormulaCardLines,
  formatKVLines,
  formatSummaryCardLines,
  printAlert,
  printCompletedRow,
  printFormulaCard,
  printHeader,
  printKV,
  printSection,
  printSubGroup,
  printSummaryCard,
  wrapMultiline as wrapWidgetText,
} from './widgets.ts';
