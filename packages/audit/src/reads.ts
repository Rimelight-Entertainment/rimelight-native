const READ_SUFFIXES = [".download", ".thumb", ".view", ".read", ".export", ".list"] as const;

/** True for actions that only read data (skipped when settings.logReads is false). */
export function isReadAction(action: string): boolean {
  return READ_SUFFIXES.some((suffix) => action.endsWith(suffix));
}
