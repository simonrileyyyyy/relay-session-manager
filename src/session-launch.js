// Pure launch-state helpers shared by main and unit tests.

/** Decide whether an open-terminal request should create a new CLI session. */
function shouldStartFresh({ isNew, isPlainTerminal, hasCachedSession }) {
  if (isNew) return true;
  if (isPlainTerminal) return false;
  return !hasCachedSession;
}

/** Archived transcript sessions must be restored before they can be resumed. */
function shouldBlockArchivedSession({ isNew, isPlainTerminal, archived }) {
  return !isNew && !isPlainTerminal && !!archived;
}

module.exports = { shouldStartFresh, shouldBlockArchivedSession };
